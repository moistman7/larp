use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT};

use super::execute_own_retirement_tests::{FlagOnDrop, StateGuard, wait_for_flag};
use super::*;

struct LineGuard;

impl LineGuard {
    fn clear() {
        let mut g = line();
        g.line.clear();
        g.written.clear();
        g.by_copy.clear();
        g.lists = 0;
        g.settling = false;
        g.poke = false;
        g.landed.clear();
        g.in_hand.clear();
    }

    fn enter() -> Self {
        Self::clear();
        Self
    }
}

impl Drop for LineGuard {
    fn drop(&mut self) {
        Self::clear();
    }
}

struct EventGuard(HANDLE);

impl Drop for EventGuard {
    fn drop(&mut self) {
        // SAFETY: owns the `CreateEventW` handle created for this test.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn assert_window_idle() {
    assert_eq!(registering_count(), 0);
    let win = SUBMIT_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    assert!(win.active.is_empty());
    assert!(win.pending_retired.is_empty());
    assert!(win.pending_release.is_empty());
    assert_eq!(win.pending_floor, 0);
}

fn assert_buries_at(flag: &AtomicBool, keep_at: u64, drop_at: u64, what: &str) {
    FINISHED.store(keep_at, Ordering::SeqCst);
    bury(keep_at);
    assert!(!flag.load(Ordering::SeqCst), "{what} dropped early at {keep_at}");
    FINISHED.store(drop_at, Ordering::SeqCst);
    bury(drop_at);
    assert!(wait_for_flag(flag), "{what} not dropped at {drop_at}");
}

#[test]
fn finish_run_own_defers_retire_and_respects_idle_retire_gate() {
    let _state = StateGuard::enter(10, 10);
    assert_window_idle();

    // Active `run_own` guard blocks `IdleRetireGateGuard` and defers both `retire`
    // and `retire_release` until `finish_run_own` stamps `STARTED + 1` (11).
    let deferred = Arc::new(AtomicBool::new(false));
    let deferred_release = Arc::new(AtomicBool::new(false));
    let own = enter_submit_guard();
    assert_eq!(registering_count(), 1);
    assert!(try_enter_idle_retire_gate().is_none());
    retire(FlagOnDrop(Arc::clone(&deferred)));
    retire_release(64, FlagOnDrop(Arc::clone(&deferred_release)));
    assert!(!deferred.load(Ordering::SeqCst));
    assert!(!deferred_release.load(Ordering::SeqCst));

    own.finish_run_own();
    assert_window_idle();
    assert_eq!(STARTED.load(Ordering::SeqCst), 10);
    assert_eq!(retired_waiting(), 2);

    // Once `finish_run_own` releases `REGISTERING`, a fresh idle retirement while
    // `STARTED <= FINISHED` can enter `IdleRetireGateGuard` and drop immediately,
    // while items retired during `run_own` remain deferred until `bury(11)`.
    assert!(try_enter_idle_retire_gate().is_some());
    let idle_after = Arc::new(AtomicBool::new(false));
    retire(FlagOnDrop(Arc::clone(&idle_after)));
    assert!(idle_after.load(Ordering::SeqCst));

    assert_buries_at(&deferred, 10, 11, "finish_run_own retire");
    assert!(wait_for_flag(&deferred_release));
    assert_eq!(retired_waiting(), 0);

    // Behind an in-flight submission (`STARTED = 12 > FINISHED = 11`), `finish_run_own`
    // stamps at `STARTED + 1` (13) so landing 12 does not drop prematurely.
    STARTED.store(12, Ordering::SeqCst);
    FINISHED.store(11, Ordering::SeqCst);
    let behind_inflight = Arc::new(AtomicBool::new(false));
    let own = enter_submit_guard();
    retire(FlagOnDrop(Arc::clone(&behind_inflight)));
    own.finish_run_own();
    assert_eq!(STARTED.load(Ordering::SeqCst), 12);
    assert_buries_at(&behind_inflight, 12, 13, "behind-inflight run_own retire");
    assert_eq!(retired_waiting(), 0);

    // Racing `try_enter_idle_retire_gate` CAS loss against `run_own` (`finish_run_own`)
    // must defer into `SUBMIT_WINDOW` and survive `bury(13)` until `14`.
    STARTED.store(13, Ordering::SeqCst);
    FINISHED.store(13, Ordering::SeqCst);
    let zero_reg_seen = Arc::new(Barrier::new(2));
    let own_entered = Arc::new(Barrier::new(2));
    let raced = Arc::new(AtomicBool::new(false));
    std::thread::scope(|s| {
        let (zero_reg_t, own_entered_t, raced_t) =
            (Arc::clone(&zero_reg_seen), Arc::clone(&own_entered), Arc::clone(&raced));
        let retirer = s.spawn(move || {
            RETIRE_AFTER_ZERO_REG_HOOK.with(|slot| {
                slot.set(Some(Box::new(move || {
                    zero_reg_t.wait();
                    own_entered_t.wait();
                })));
            });
            retire(FlagOnDrop(raced_t));
        });
        zero_reg_seen.wait();
        let own = enter_submit_guard();
        own_entered.wait();
        retirer.join().unwrap();
        assert!(!raced.load(Ordering::SeqCst));
        own.finish_run_own();
    });
    assert_window_idle();
    assert_buries_at(&raced, 13, 14, "zero-reg raced run_own retire");
    assert_eq!(retired_waiting(), 0);
}

#[test]
fn run_own_and_concurrent_aborting_guard_drop_preserve_pending_floor() {
    let _state = StateGuard::enter(50, 50);

    // Overlapping `run_own` + aborting `submit` guard: items stay queued past
    // `finish_run_own` with `pending_floor = 51` and must survive `drop(aborting_guard)`.
    let retired_on_drop = Arc::new(AtomicBool::new(false));
    let release_on_drop = Arc::new(AtomicBool::new(false));
    let own_guard = enter_submit_guard();
    let aborting_guard = enter_submit_guard();
    retire(FlagOnDrop(Arc::clone(&retired_on_drop)));
    retire_release(64, FlagOnDrop(Arc::clone(&release_on_drop)));
    own_guard.finish_run_own();
    assert_eq!(registering_count(), 1);
    {
        let win = SUBMIT_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!((win.active.len(), win.pending_retired.len(), win.pending_release.len()), (1, 1, 1));
        assert_eq!(win.pending_floor, 51);
    }

    drop(aborting_guard);
    assert_window_idle();
    assert_eq!(STARTED.load(Ordering::SeqCst), 50);
    assert!(!retired_on_drop.load(Ordering::SeqCst));
    assert!(!release_on_drop.load(Ordering::SeqCst));
    bury(50);
    assert!(!retired_on_drop.load(Ordering::SeqCst));
    STARTED.store(51, Ordering::SeqCst);
    FINISHED.store(51, Ordering::SeqCst);
    bury(51);
    assert!(retired_on_drop.load(Ordering::SeqCst));
    assert!(wait_for_flag(&release_on_drop));
    assert_eq!(retired_waiting(), 0);

    // Same `pending_floor` preservation on panic unwind.
    let retired_on_unwind = Arc::new(AtomicBool::new(false));
    let own_guard = enter_submit_guard();
    let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _unwinding = enter_submit_guard();
        retire(FlagOnDrop(Arc::clone(&retired_on_unwind)));
        own_guard.finish_run_own();
        assert_eq!(SUBMIT_WINDOW.lock().unwrap_or_else(|e| e.into_inner()).pending_floor, 52);
        panic!("simulated submit unwind after overlapping finish_run_own");
    }));
    assert!(panic_res.is_err());
    assert_window_idle();
    assert!(!retired_on_unwind.load(Ordering::SeqCst));
    STARTED.store(52, Ordering::SeqCst);
    FINISHED.store(52, Ordering::SeqCst);
    bury(52);
    assert!(retired_on_unwind.load(Ordering::SeqCst));

    // When `pending_floor == 0` and `STARTED <= FINISHED`, aborting drops immediately (#1448).
    let abort_idle = Arc::new(AtomicBool::new(false));
    {
        let _idle_abort = enter_submit_guard();
        retire(FlagOnDrop(Arc::clone(&abort_idle)));
        assert!(!abort_idle.load(Ordering::SeqCst));
    }
    assert!(abort_idle.load(Ordering::SeqCst));
    assert_window_idle();

    // `advance_started()` also clears `pending_floor` once idle while returning exact `STARTED`.
    let advanced_item = Arc::new(AtomicBool::new(false));
    let own_guard = enter_submit_guard();
    let submit_guard = enter_submit_guard();
    retire(FlagOnDrop(Arc::clone(&advanced_item)));
    own_guard.finish_run_own();
    assert_eq!(SUBMIT_WINDOW.lock().unwrap_or_else(|e| e.into_inner()).pending_floor, 53);
    assert_eq!(submit_guard.advance_started(), 53);
    assert_window_idle();
    assert!(!advanced_item.load(Ordering::SeqCst));
    FINISHED.store(53, Ordering::SeqCst);
    bury(53);
    assert!(advanced_item.load(Ordering::SeqCst));
    assert_eq!(retired_waiting(), 0);
}

#[test]
fn concurrent_submit_and_run_own_guards_interleave_with_retirements() {
    let _state = StateGuard::enter(100, 100);

    // Deterministic barrier-synchronized overlap in both `finish_run_own`-before-`advance_started`
    // (`pending_floor` carry-over to `base + 1`) and `advance_started`-before-`finish_run_own`
    // (`base + 2`).
    for round in 0..8u64 {
        let base = 100 + round * 2;
        STARTED.store(base, Ordering::SeqCst);
        FINISHED.store(base, Ordering::SeqCst);
        let entered = Arc::new(Barrier::new(3));
        let retired_ready = Arc::new(Barrier::new(3));
        let phase_handoff = Arc::new(Barrier::new(2));
        let dropped_retire = Arc::new(AtomicBool::new(false));
        let dropped_release = Arc::new(AtomicBool::new(false));
        let own_first = round.is_multiple_of(2);

        std::thread::scope(|s| {
            let (entered_s, retired_s, handoff_s) = (&entered, &retired_ready, &phase_handoff);
            s.spawn(move || {
                let submit = enter_submit_guard();
                entered_s.wait();
                retired_s.wait();
                if own_first {
                    handoff_s.wait();
                }
                let this_submission = submit.advance_started();
                assert_eq!(this_submission, base + 1);
                FINISHED.store(this_submission, Ordering::SeqCst);
                bury(this_submission);
                if !own_first {
                    handoff_s.wait();
                }
            });

            let (entered_o, retired_o, handoff_o) = (&entered, &retired_ready, &phase_handoff);
            s.spawn(move || {
                let own = enter_submit_guard();
                entered_o.wait();
                retired_o.wait();
                if !own_first {
                    handoff_o.wait();
                }
                own.finish_run_own();
                if own_first {
                    handoff_o.wait();
                }
            });

            entered.wait();
            assert_eq!(registering_count(), 2);
            retire(FlagOnDrop(Arc::clone(&dropped_retire)));
            retire_release(64, FlagOnDrop(Arc::clone(&dropped_release)));
            bury(base);
            assert!(!dropped_retire.load(Ordering::SeqCst));
            assert!(!dropped_release.load(Ordering::SeqCst));
            retired_ready.wait();
        });

        assert_window_idle();
        if own_first {
            assert!(dropped_retire.load(Ordering::SeqCst));
            assert!(wait_for_flag(&dropped_release));
        } else {
            assert!(!dropped_retire.load(Ordering::SeqCst));
            assert!(!dropped_release.load(Ordering::SeqCst));
            STARTED.store(base + 2, Ordering::SeqCst);
            FINISHED.store(base + 2, Ordering::SeqCst);
            bury(base + 2);
            assert!(dropped_retire.load(Ordering::SeqCst));
            assert!(wait_for_flag(&dropped_release));
        }
        assert_eq!(retired_waiting(), 0);
    }

    // Free-running stress overlapping `advance_started`, `finish_run_own`, unwinds, and `bury`.
    STARTED.store(500, Ordering::SeqCst);
    FINISHED.store(500, Ordering::SeqCst);
    let total_retired = Arc::new(AtomicUsize::new(0));
    let total_dropped = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));

    struct CountOnDrop(Arc<AtomicUsize>);
    impl Drop for CountOnDrop {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    std::thread::scope(|s| {
        let stop_sub = &stop;
        s.spawn(move || {
            for _ in 0..250 {
                let submit = enter_submit_guard();
                std::thread::yield_now();
                let next = submit.advance_started();
                FINISHED.store(next, Ordering::SeqCst);
                bury(next);
            }
            stop_sub.store(true, Ordering::Release);
        });

        let stop_own = &stop;
        s.spawn(move || {
            let mut i = 0u32;
            while !stop_own.load(Ordering::Acquire) {
                i += 1;
                if i.is_multiple_of(37) {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let _own = enter_submit_guard();
                        panic!("run_own unwind");
                    }));
                } else {
                    let own = enter_submit_guard();
                    std::thread::yield_now();
                    own.finish_run_own();
                }
            }
        });

        for _ in 0..2 {
            let (stop_r, total_retired, total_dropped) = (&stop, &total_retired, &total_dropped);
            s.spawn(move || {
                while !stop_r.load(Ordering::Acquire) {
                    total_retired.fetch_add(1, Ordering::SeqCst);
                    retire(CountOnDrop(Arc::clone(total_dropped)));
                }
            });
        }
    });

    assert_window_idle();
    let final_sub = STARTED.fetch_add(1, Ordering::SeqCst) + 1;
    FINISHED.store(final_sub, Ordering::SeqCst);
    bury(final_sub);
    assert_eq!(total_dropped.load(Ordering::SeqCst), total_retired.load(Ordering::SeqCst));
    assert_eq!(retired_waiting(), 0);
}

mod mock_host {
    use std::ffi::c_void;
    use std::mem::{ManuallyDrop, offset_of, size_of};
    use std::ops::Deref;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{CloseHandle, E_FAIL, E_NOINTERFACE, E_POINTER, HANDLE, S_OK};
    use windows::Win32::System::Threading::SetEvent;
    use windows::core::{GUID, HRESULT, IUnknown, Interface};

    use super::super::*;

    /// Recorded mock queue operation:
    /// - `Execute(lists, guard_active, started, submitted_locked)`
    /// - `Signal(fence, value, guard_active, started, submitted_locked)`
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(super) enum QueueOp {
        Execute(Vec<usize>, bool, u64, bool),
        Signal(usize, u64, bool, u64, bool),
    }

    pub(super) struct ExecutePause {
        target_list: usize,
        entered: (Mutex<bool>, Condvar),
        release: (Mutex<bool>, Condvar),
        timed_out: AtomicBool,
    }

    impl ExecutePause {
        pub(super) fn new(target_list: usize) -> Arc<Self> {
            Arc::new(Self {
                target_list,
                entered: (Mutex::new(false), Condvar::new()),
                release: (Mutex::new(false), Condvar::new()),
                timed_out: AtomicBool::new(false),
            })
        }

        fn wait_flag((lock, cv): &(Mutex<bool>, Condvar), deadline: Instant) -> bool {
            let mut flag = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*flag {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                flag = cv.wait_timeout(flag, left).unwrap_or_else(|e| e.into_inner()).0;
            }
            true
        }

        pub(super) fn wait_entered(&self) {
            assert!(
                Self::wait_flag(&self.entered, Instant::now() + Duration::from_secs(2)),
                "timed out waiting for ExecuteCommandLists entry"
            );
        }

        pub(super) fn allow_proceed(&self) {
            *self.release.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
            self.release.1.notify_all();
        }

        fn block_until_released(&self, deadline: Instant) {
            *self.entered.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
            self.entered.1.notify_all();
            // The COM callback must return normally even if the observer stalls.
            if !Self::wait_flag(&self.release, deadline) {
                self.timed_out.store(true, Ordering::Relaxed);
            }
        }

        pub(super) fn assert_released(&self) {
            assert!(
                !self.timed_out.load(Ordering::Relaxed),
                "timed out waiting for ExecutePause release"
            );
        }
    }

    #[test]
    fn execute_pause_records_expired_wait_and_accepts_release() {
        let expired = ExecutePause::new(0);
        expired.block_until_released(Instant::now());
        assert!(expired.timed_out.load(Ordering::Relaxed));

        let released = ExecutePause::new(0);
        released.allow_proceed();
        released.block_until_released(Instant::now() + Duration::from_secs(2));
        released.assert_released();
    }

    #[derive(Default)]
    pub(super) struct QueueState {
        pub(super) ops: Vec<QueueOp>,
        fences: Vec<usize>,
        submitted_ptr: usize,
        pause: Option<Arc<ExecutePause>>,
        defer_signal: bool,
        fail_signal_fence: Option<usize>,
    }

    impl QueueState {
        fn is_submitted_locked(&self) -> bool {
            self.submitted_ptr != 0
                && matches!(
                    // SAFETY: `MockHostGuard` pins boxed `Host` and zeroes `submitted_ptr` in `Drop`.
                    unsafe { &*(self.submitted_ptr as *const Mutex<[u64; 2]>) }.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                )
        }
    }

    #[repr(C)]
    struct SyncVtbl<const N: usize>([*const (); N]);
    // SAFETY: table holds only static function pointers.
    unsafe impl<const N: usize> Sync for SyncVtbl<N> {}

    #[repr(C)]
    struct ComHeader {
        #[allow(dead_code)]
        vtbl: *const *const (),
        refs: AtomicU32,
    }

    #[repr(C)]
    struct MockCom<T> {
        header: ComHeader,
        data: T,
    }

    struct MockFenceData {
        completed: AtomicU64,
        waiters: Mutex<Vec<(u64, usize)>>,
    }

    impl MockFenceData {
        fn complete_to(&self, value: u64) {
            self.completed.fetch_max(value, Ordering::SeqCst);
            let done = self.completed.load(Ordering::SeqCst);
            let mut waiters = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
            let mut i = 0;
            while i < waiters.len() {
                if waiters[i].0 <= done {
                    let (_, ev_raw) = waiters.swap_remove(i);
                    if ev_raw != 0 {
                        // SAFETY: `SetEventOnCompletion` caller passed a live Win32 event handle.
                        let _ = unsafe { SetEvent(HANDLE(ev_raw as *mut c_void)) };
                    }
                } else {
                    i += 1;
                }
            }
        }
    }

    type MockDevice = MockCom<()>;
    type MockQueue = MockCom<Arc<Mutex<QueueState>>>;
    type MockFence = MockCom<MockFenceData>;
    type MockGraphicsList = MockCom<()>;

    const KIND_DEVICE: u8 = 0;
    const KIND_QUEUE: u8 = 1;
    const KIND_FENCE: u8 = 2;
    const KIND_LIST: u8 = 3;
    const KIND_NON_CMD_LIST: u8 = 4;

    static UNEXPECTED_CALLS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn com_add_ref(this: *mut c_void) -> u32 {
        // SAFETY: every mock COM object starts with `#[repr(C)] ComHeader`.
        unsafe { &*this.cast::<ComHeader>() }.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn com_query<const KIND: u8>(
        this: *mut c_void,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        let ok = !iid.is_null() && {
            // SAFETY: caller supplied a non-null `iid`.
            let g = unsafe { &*iid };
            let base = *g == IUnknown::IID || *g == ID3D12Object::IID;
            match KIND {
                KIND_DEVICE => base || *g == ID3D12Device::IID,
                KIND_QUEUE => base || *g == ID3D12DeviceChild::IID || *g == ID3D12Pageable::IID || *g == ID3D12CommandQueue::IID,
                KIND_FENCE => base || *g == ID3D12DeviceChild::IID || *g == ID3D12Pageable::IID || *g == ID3D12Fence::IID,
                KIND_LIST => base || *g == ID3D12DeviceChild::IID || *g == ID3D12CommandList::IID || *g == ID3D12GraphicsCommandList::IID,
                _ => base || *g == ID3D12DeviceChild::IID || *g == ID3D12GraphicsCommandList::IID,
            }
        };
        if ok {
            // SAFETY: `this` is a live mock COM object.
            unsafe {
                com_add_ref(this);
                *out = this;
            }
            S_OK
        } else {
            // SAFETY: `out` checked non-null above.
            unsafe { *out = std::ptr::null_mut() };
            E_NOINTERFACE
        }
    }

    unsafe extern "system" fn com_release<T>(this: *mut c_void) -> u32 {
        // SAFETY: `this` was allocated via `Box::into_raw(Box<T>)` with `ComHeader` at offset 0.
        let prev = unsafe { &*this.cast::<ComHeader>() }.refs.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            drop(unsafe { Box::from_raw(this.cast::<T>()) });
        }
        prev - 1
    }

    unsafe extern "system" fn mock_unexpected() -> HRESULT {
        UNEXPECTED_CALLS.fetch_add(1, Ordering::SeqCst);
        E_FAIL
    }

    unsafe extern "system" fn ok_hr(_this: *mut c_void) -> HRESULT {
        S_OK
    }

    unsafe extern "system" fn queue_execute(this: *mut c_void, num: u32, pp_lists: *const *mut c_void) {
        // SAFETY: `this` is a live `MockQueue`.
        let obj = unsafe { &*this.cast::<MockQueue>() };
        let lists = if num > 0 && !pp_lists.is_null() {
            // SAFETY: caller passed `num` command list pointers.
            unsafe { std::slice::from_raw_parts(pp_lists, num as usize) }.iter().map(|&p| p as usize).collect()
        } else {
            Vec::new()
        };
        let pause = {
            let mut s = obj.data.lock().unwrap_or_else(|e| e.into_inner());
            let locked = s.is_submitted_locked();
            s.ops.push(QueueOp::Execute(lists.clone(), registering_count() > 0, STARTED.load(Ordering::SeqCst), locked));
            s.pause.as_ref().filter(|p| lists.contains(&p.target_list)).cloned()
        };
        if let Some(pause) = pause {
            pause.block_until_released(Instant::now() + Duration::from_secs(2));
        }
    }

    unsafe extern "system" fn queue_signal(this: *mut c_void, fence: *mut c_void, value: u64) -> HRESULT {
        // SAFETY: `this` is a live `MockQueue`.
        let obj = unsafe { &*this.cast::<MockQueue>() };
        let (known, defer, fail_this) = {
            let mut s = obj.data.lock().unwrap_or_else(|e| e.into_inner());
            let locked = s.is_submitted_locked();
            s.ops.push(QueueOp::Signal(fence as usize, value, registering_count() > 0, STARTED.load(Ordering::SeqCst), locked));
            let fail_once = s.fail_signal_fence == Some(fence as usize);
            if fail_once {
                s.fail_signal_fence = None;
            }
            (s.fences.contains(&(fence as usize)), s.defer_signal, fail_once)
        };
        if fail_this {
            return E_FAIL;
        }
        if known && !defer && !fence.is_null() {
            // SAFETY: registered in `s.fences`, so `fence` points to a live `MockFence`.
            unsafe { &*fence.cast::<MockFence>() }.data.complete_to(value);
        }
        S_OK
    }

    unsafe extern "system" fn fence_completed(this: *mut c_void) -> u64 {
        // SAFETY: `this` is a live `MockFence`.
        unsafe { &*this.cast::<MockFence>() }.data.completed.load(Ordering::SeqCst)
    }

    unsafe extern "system" fn fence_set_event(this: *mut c_void, value: u64, event: HANDLE) -> HRESULT {
        // SAFETY: `this` is a live `MockFence`.
        let obj = unsafe { &*this.cast::<MockFence>() };
        let mut waiters = obj.data.waiters.lock().unwrap_or_else(|e| e.into_inner());
        if obj.data.completed.load(Ordering::SeqCst) >= value {
            drop(waiters);
            if !event.0.is_null() {
                // SAFETY: caller supplied a valid Win32 event handle.
                let _ = unsafe { SetEvent(event) };
            }
        } else {
            waiters.push((value, event.0 as usize));
        }
        S_OK
    }

    unsafe extern "system" fn fence_signal(this: *mut c_void, value: u64) -> HRESULT {
        // SAFETY: `this` is a live `MockFence`.
        unsafe { &*this.cast::<MockFence>() }.data.complete_to(value);
        S_OK
    }

    const DEVICE_SLOTS: usize = size_of::<ID3D12Device_Vtbl>() / size_of::<*const ()>();
    const QUEUE_SLOTS: usize = size_of::<ID3D12CommandQueue_Vtbl>() / size_of::<*const ()>();
    const FENCE_SLOTS: usize = size_of::<ID3D12Fence_Vtbl>() / size_of::<*const ()>();
    const LIST_SLOTS: usize = size_of::<ID3D12GraphicsCommandList_Vtbl>() / size_of::<*const ()>();

    static DEVICE_VTBL: SyncVtbl<DEVICE_SLOTS> = SyncVtbl(const {
        let mut t = [mock_unexpected as *const (); DEVICE_SLOTS];
        t[0] = com_query::<KIND_DEVICE> as *const ();
        t[1] = com_add_ref as *const ();
        t[2] = com_release::<MockDevice> as *const ();
        t[offset_of!(ID3D12Device_Vtbl, GetDeviceRemovedReason) / size_of::<*const ()>()] = ok_hr as *const ();
        t
    });
    static QUEUE_VTBL: SyncVtbl<QUEUE_SLOTS> = SyncVtbl(const {
        let mut t = [mock_unexpected as *const (); QUEUE_SLOTS];
        t[0] = com_query::<KIND_QUEUE> as *const ();
        t[1] = com_add_ref as *const ();
        t[2] = com_release::<MockQueue> as *const ();
        t[offset_of!(ID3D12CommandQueue_Vtbl, ExecuteCommandLists) / size_of::<*const ()>()] = queue_execute as *const ();
        t[offset_of!(ID3D12CommandQueue_Vtbl, Signal) / size_of::<*const ()>()] = queue_signal as *const ();
        t[offset_of!(ID3D12CommandQueue_Vtbl, Wait) / size_of::<*const ()>()] = ok_hr as *const ();
        t
    });
    static FENCE_VTBL: SyncVtbl<FENCE_SLOTS> = SyncVtbl(const {
        let mut t = [mock_unexpected as *const (); FENCE_SLOTS];
        t[0] = com_query::<KIND_FENCE> as *const ();
        t[1] = com_add_ref as *const ();
        t[2] = com_release::<MockFence> as *const ();
        t[offset_of!(ID3D12Fence_Vtbl, GetCompletedValue) / size_of::<*const ()>()] = fence_completed as *const ();
        t[offset_of!(ID3D12Fence_Vtbl, SetEventOnCompletion) / size_of::<*const ()>()] = fence_set_event as *const ();
        t[offset_of!(ID3D12Fence_Vtbl, Signal) / size_of::<*const ()>()] = fence_signal as *const ();
        t
    });
    static LIST_VTBL: SyncVtbl<LIST_SLOTS> = SyncVtbl(const {
        let mut t = [mock_unexpected as *const (); LIST_SLOTS];
        t[0] = com_query::<KIND_LIST> as *const ();
        t[1] = com_add_ref as *const ();
        t[2] = com_release::<MockGraphicsList> as *const ();
        t
    });
    static NON_CMD_LIST_VTBL: SyncVtbl<LIST_SLOTS> = SyncVtbl(const {
        let mut t = [mock_unexpected as *const (); LIST_SLOTS];
        t[0] = com_query::<KIND_NON_CMD_LIST> as *const ();
        t[1] = com_add_ref as *const ();
        t[2] = com_release::<MockGraphicsList> as *const ();
        t
    });

    fn into_com<T, I: Interface>(vtbl: *const *const (), data: T) -> I {
        let raw = Box::into_raw(Box::new(MockCom {
            header: ComHeader { vtbl, refs: AtomicU32::new(1) },
            data,
        }));
        // SAFETY: `MockCom<T>` begins with vtable matching `I` and refcount 1.
        unsafe { I::from_raw(raw.cast()) }
    }

    pub(super) fn new_mock_fence(state: Option<&Arc<Mutex<QueueState>>>) -> ID3D12Fence {
        let fence: ID3D12Fence = into_com(
            FENCE_VTBL.0.as_ptr(),
            MockFenceData { completed: AtomicU64::new(0), waiters: Mutex::new(Vec::new()) },
        );
        if let Some(state) = state {
            state.lock().unwrap_or_else(|e| e.into_inner()).fences.push(fence.as_raw() as usize);
        }
        fence
    }

    pub(super) fn new_mock_graphics_list() -> ID3D12GraphicsCommandList {
        into_com(LIST_VTBL.0.as_ptr(), ())
    }

    pub(super) fn new_mock_non_command_list() -> ID3D12GraphicsCommandList {
        into_com(NON_CMD_LIST_VTBL.0.as_ptr(), ())
    }

    pub(super) struct MockHostGuard {
        host: ManuallyDrop<Box<Host>>,
        pub(super) graphics_state: Arc<Mutex<QueueState>>,
        pub(super) compute_state: Arc<Mutex<QueueState>>,
    }

    impl MockHostGuard {
        pub(super) fn new() -> Self {
            UNEXPECTED_CALLS.store(0, Ordering::SeqCst);
            let graphics_state: Arc<Mutex<QueueState>> = Arc::default();
            let compute_state: Arc<Mutex<QueueState>> = Arc::default();
            // SAFETY: plain auto-reset event creation.
            let event = unsafe { CreateEventW(None, false, false, None) }.expect("create host test event");
            let host = Box::new(Host {
                device: into_com(DEVICE_VTBL.0.as_ptr(), ()),
                queues: [
                    into_com(QUEUE_VTBL.0.as_ptr(), Arc::clone(&graphics_state)),
                    into_com(QUEUE_VTBL.0.as_ptr(), Arc::clone(&compute_state)),
                ],
                fences: [
                    new_mock_fence(Some(&graphics_state)),
                    new_mock_fence(Some(&compute_state)),
                ],
                submitted: Mutex::new([0; 2]),
                graphics_queue_lock: Mutex::new(()),
                graphics_queues: Err("mock has no Vulkan queue information".into()),
                signalled: [const { AtomicU64::new(0) }; 2],
                waited: Mutex::new([0; 2]),
                ordered: [const { AtomicU64::new(0) }; 2],
                sends_made: std::sync::atomic::AtomicBool::new(false),
                sends_at: AtomicU64::new(0),
                run_own_fence: AtomicU64::new(0),
                copy_queue: into_com::<Arc<Mutex<QueueState>>, _>(QUEUE_VTBL.0.as_ptr(), Arc::default()),
                copy_fence: new_mock_fence(None),
                copy_sent: AtomicU64::new(0),
                copy_waited: Mutex::new([0; 2]),
                tiles_fence: new_mock_fence(None),
                tiles_sent: AtomicU64::new(0),
                tiles_waited: AtomicU64::new(0),
                event,
                rtv_size: 32,
                messages: None,
                presenter: Mutex::new(None),
                pix_queue_events: [Mutex::default(), Mutex::default()],
                adapter: None,
                neutral: OnceLock::new(),
                neutral_init: Mutex::new(()),
                uma: false,
                cache_coherent_uma: false,
            });
            let submitted_ptr = (&raw const host.submitted) as usize;
            graphics_state.lock().unwrap_or_else(|e| e.into_inner()).submitted_ptr = submitted_ptr;
            compute_state.lock().unwrap_or_else(|e| e.into_inner()).submitted_ptr = submitted_ptr;
            Self { host: ManuallyDrop::new(host), graphics_state, compute_state }
        }

        pub(super) fn set_pause(&self, pause: Option<Arc<ExecutePause>>) {
            self.graphics_state.lock().unwrap_or_else(|e| e.into_inner()).pause = pause;
        }

        pub(super) fn set_graphics_defer_signal(&self, defer: bool) {
            self.graphics_state.lock().unwrap_or_else(|e| e.into_inner()).defer_signal = defer;
        }

        pub(super) fn set_fail_signal_fence(&self, fence: Option<usize>) {
            self.graphics_state.lock().unwrap_or_else(|e| e.into_inner()).fail_signal_fence = fence;
        }

        pub(super) fn take_ops(&self) -> Vec<QueueOp> {
            std::mem::take(&mut self.graphics_state.lock().unwrap_or_else(|e| e.into_inner()).ops)
        }

        pub(super) fn take_compute_ops(&self) -> Vec<QueueOp> {
            std::mem::take(&mut self.compute_state.lock().unwrap_or_else(|e| e.into_inner()).ops)
        }

        pub(super) fn assert_no_unexpected_calls(&self) {
            assert_eq!(UNEXPECTED_CALLS.load(Ordering::SeqCst), 0, "unexpected D3D12 COM vtable call");
        }
    }

    impl Deref for MockHostGuard {
        type Target = Host;
        fn deref(&self) -> &Self::Target {
            &self.host
        }
    }

    impl Drop for MockHostGuard {
        fn drop(&mut self) {
            self.graphics_state.lock().unwrap_or_else(|e| e.into_inner()).submitted_ptr = 0;
            self.compute_state.lock().unwrap_or_else(|e| e.into_inner()).submitted_ptr = 0;
            let event = self.host.event;
            // SAFETY: `self.host` is dropped once here before closing `event`.
            unsafe {
                ManuallyDrop::drop(&mut self.host);
                let _ = CloseHandle(event);
            }
        }
    }
}

#[test]
fn run_own_serializes_with_submit_under_submitted_lock_and_orders_retire() {
    let _state = StateGuard::enter(10, 10);
    let host = mock_host::MockHostGuard::new();
    let own_list = mock_host::new_mock_graphics_list();
    let own_fence = mock_host::new_mock_fence(Some(&host.graphics_state));
    let host_gfx_fence = host.fences[crate::queues::GRAPHICS].as_raw() as usize;
    let own_list_ptr = own_list.as_raw() as usize;
    let own_fence_ptr = own_fence.as_raw() as usize;

    let pause = mock_host::ExecutePause::new(own_list_ptr);
    host.set_pause(Some(Arc::clone(&pause)));

    let deferred = Arc::new(AtomicBool::new(false));
    let (observed, locks) = std::sync::mpsc::channel();

    std::thread::scope(|s| {
        let (host_ref, list_ref, fence_ref) = (&*host, &own_list, &own_fence);
        let run_own_handle = s.spawn(move || host_ref.run_own(list_ref, fence_ref, 1));

        pause.wait_entered();
        assert_eq!(registering_count(), 1);
        assert_eq!(SUBMIT_WINDOW.lock().unwrap_or_else(|e| e.into_inner()).active.len(), 1);
        retire(FlagOnDrop(Arc::clone(&deferred)));
        assert!(!deferred.load(Ordering::SeqCst));

        let host_ref = &*host;
        let submit_handle = s.spawn(move || {
            // submit_locked registers only after taking submitted. Check
            // contention directly while the mock is inside ExecuteCommandLists.
            let submitted = host_ref.submitted.try_lock().is_err();
            let graphics = host_ref.graphics_queue_lock.try_lock().is_err();
            observed.send((submitted, graphics)).unwrap();
            host_ref.execute(&[]);
        });

        let contention = locks.recv_timeout(std::time::Duration::from_secs(2));

        // While `run_own` holds `self.submitted`, `Host::submit` cannot advance `STARTED`
        // or signal `fences[GRAPHICS]` ahead of `run_own`.
        let started = STARTED.load(Ordering::SeqCst);
        let released = deferred.load(Ordering::SeqCst);
        let count = host.graphics_state.lock().unwrap_or_else(|e| e.into_inner()).ops.len();
        pause.allow_proceed();
        run_own_handle.join().expect("run_own thread").expect("run_own succeeds");
        submit_handle.join().expect("submit thread");
        pause.assert_released();
        assert_eq!(contention.unwrap(), (true, true));
        assert_eq!((started, released, count), (10, false, 1));
    });

    assert_window_idle();
    assert_eq!(STARTED.load(Ordering::SeqCst), 11);
    assert_eq!(FINISHED.load(Ordering::SeqCst), 11);
    assert!(deferred.load(Ordering::SeqCst));
    assert_eq!(retired_waiting(), 0);
    assert_eq!(unsafe { own_fence.GetCompletedValue() }, 1);
    assert_eq!(host.run_own_fence.load(Ordering::SeqCst), 1);
    assert_eq!(unsafe { host.fences[crate::queues::GRAPHICS].GetCompletedValue() }, 2);
    assert_eq!(
        host.take_ops(),
        vec![
            mock_host::QueueOp::Execute(vec![own_list_ptr], true, 10, true),
            mock_host::QueueOp::Signal(own_fence_ptr, 1, true, 10, true),
            mock_host::QueueOp::Signal(host_gfx_fence, 1, true, 10, true),
            mock_host::QueueOp::Signal(host_gfx_fence, 2, false, 11, true),
        ]
    );
    host.assert_no_unexpected_calls();
}

#[test]
fn run_own_waits_for_submitted_and_retire_gate_and_defers_behind_late_submit() {
    let _state = StateGuard::enter(20, 20);
    let host = mock_host::MockHostGuard::new();
    let own_list = mock_host::new_mock_graphics_list();
    let own_fence = mock_host::new_mock_fence(Some(&host.graphics_state));
    let host_gfx_fence = host.fences[crate::queues::GRAPHICS].as_raw() as usize;
    let own_list_ptr = own_list.as_raw() as usize;
    let own_fence_ptr = own_fence.as_raw() as usize;

    // Part A: `run_own` enters `enter_submit_guard` before blocking on `self.submitted`,
    // keeping concurrent `retire()` deferred while awaiting `submitted`.
    let held = host.submitted.lock().unwrap_or_else(|e| e.into_inner());
    let blocked_retire = Arc::new(AtomicBool::new(false));
    std::thread::scope(|s| {
        let started_thread = Arc::new(AtomicBool::new(false));
        let (host_ref, list_ref, fence_ref, started_t) =
            (&*host, &own_list, &own_fence, Arc::clone(&started_thread));
        let handle = s.spawn(move || {
            started_t.store(true, Ordering::SeqCst);
            host_ref.run_own(list_ref, fence_ref, 2)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !started_thread.load(Ordering::SeqCst) || registering_count() == 0 {
            assert!(std::time::Instant::now() < deadline, "run_own did not enter guard");
            std::thread::yield_now();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(registering_count(), 1);
        assert!(host.graphics_state.lock().unwrap_or_else(|e| e.into_inner()).ops.is_empty());
        assert_eq!(host.run_own_fence.load(Ordering::SeqCst), 0);
        retire(FlagOnDrop(Arc::clone(&blocked_retire)));
        assert!(!blocked_retire.load(Ordering::SeqCst));
        drop(held);
        handle.join().expect("run_own thread").expect("run_own succeeds");
    });
    assert_window_idle();
    assert!(!blocked_retire.load(Ordering::SeqCst));
    assert_eq!(host.run_own_fence.load(Ordering::SeqCst), 1);
    assert_eq!(
        host.take_ops(),
        vec![
            mock_host::QueueOp::Execute(vec![own_list_ptr], true, 20, true),
            mock_host::QueueOp::Signal(own_fence_ptr, 2, true, 20, true),
            mock_host::QueueOp::Signal(host_gfx_fence, 1, true, 20, true),
        ]
    );

    // Part B: Active `IdleRetireGateGuard` (#1448) blocks `Host::run_own` inside
    // `enter_submit_guard` before touching `self.submitted` or emitting queue ops.
    let gate = try_enter_idle_retire_gate().expect("idle gate should enter");
    assert_eq!(retire_gate_depth(), 1);
    let blocked_on_gate = Arc::new(AtomicBool::new(false));
    let run_own_done = Arc::new(AtomicBool::new(false));
    std::thread::scope(|s| {
        let (host_ref, list_ref, fence_ref) = (&*host, &own_list, &own_fence);
        let (blocked_t, done_t) = (Arc::clone(&blocked_on_gate), Arc::clone(&run_own_done));
        let handle = s.spawn(move || {
            ENTER_SUBMIT_GUARD_HOOK.with(|slot| {
                slot.set(Some((
                    GuardHookStage::BlockedOnRetireGate,
                    Box::new(move || blocked_t.store(true, Ordering::SeqCst)),
                )));
            });
            let res = host_ref.run_own(list_ref, fence_ref, 3);
            done_t.store(true, Ordering::SeqCst);
            res
        });
        assert!(wait_for_flag(&blocked_on_gate));
        std::thread::sleep(std::time::Duration::from_millis(15));
        assert!(!run_own_done.load(Ordering::SeqCst));
        assert!(host.graphics_state.lock().unwrap_or_else(|e| e.into_inner()).ops.is_empty());
        drop(gate);
        handle.join().expect("gated run_own").expect("run_own succeeds");
    });
    assert_window_idle();
    assert_eq!(host.run_own_fence.load(Ordering::SeqCst), 2);
    let _ = host.take_ops();

    // Part C: `run_own` behind an in-flight `late` GRAPHICS flight (`STARTED 21 > FINISHED 20`)
    // stamps retirements `22`, so `bury(21)` drops `blocked_retire` but keeps `deferred_behind_late`.
    let (late_submitted, sent) = host
        .submit(&[], true, false, crate::queues::GRAPHICS, [0; 2])
        .expect("late submit");
    assert_eq!((sent.number, sent.after_graphics), (21, 0));
    assert_eq!((STARTED.load(Ordering::SeqCst), FINISHED.load(Ordering::SeqCst)), (21, 20));
    drop(late_submitted);

    let pause = mock_host::ExecutePause::new(own_list_ptr);
    host.set_pause(Some(Arc::clone(&pause)));
    let deferred_behind_late = Arc::new(AtomicBool::new(false));
    std::thread::scope(|s| {
        let (host_ref, list_ref, fence_ref) = (&*host, &own_list, &own_fence);
        let handle = s.spawn(move || host_ref.run_own(list_ref, fence_ref, 4));
        pause.wait_entered();
        retire(FlagOnDrop(Arc::clone(&deferred_behind_late)));
        FINISHED.store(21, Ordering::SeqCst);
        bury(21);
        assert!(blocked_retire.load(Ordering::SeqCst));
        assert!(!deferred_behind_late.load(Ordering::SeqCst));
        pause.allow_proceed();
        handle.join().expect("run_own thread").expect("run_own succeeds");
        pause.assert_released();
    });
    host.set_pause(None);
    bury(21);
    assert!(!deferred_behind_late.load(Ordering::SeqCst));

    host.execute(&[]);
    assert_eq!((STARTED.load(Ordering::SeqCst), FINISHED.load(Ordering::SeqCst)), (22, 22));
    assert!(deferred_behind_late.load(Ordering::SeqCst));
    assert_eq!(retired_waiting(), 0);
    assert_eq!(host.run_own_fence.load(Ordering::SeqCst), 4);
    assert_eq!(
        host.take_ops(),
        vec![
            mock_host::QueueOp::Signal(host_gfx_fence, 3, false, 21, true),
            mock_host::QueueOp::Execute(vec![own_list_ptr], true, 21, true),
            mock_host::QueueOp::Signal(own_fence_ptr, 4, true, 21, true),
            mock_host::QueueOp::Signal(host_gfx_fence, 4, true, 21, true),
            mock_host::QueueOp::Signal(host_gfx_fence, 5, false, 22, true),
        ]
    );
    host.assert_no_unexpected_calls();
}

#[test]
fn run_own_signal_failure_and_cast_failure_guard_safety() {
    // Early return on `list.cast()?` before `enter_submit_guard` leaves state untouched.
    {
        let _state = StateGuard::enter(55, 55);
        let host = mock_host::MockHostGuard::new();
        let bad_list = mock_host::new_mock_non_command_list();
        let own_fence = mock_host::new_mock_fence(Some(&host.graphics_state));
        assert!(host.run_own(&bad_list, &own_fence, 1).is_err());
        assert_window_idle();
        assert_eq!(host.run_own_fence.load(Ordering::SeqCst), 0);
        assert!(host.take_ops().is_empty());
        host.assert_no_unexpected_calls();
    }

    // A completed caller fence covers a failed host mark.
    {
        let base = 70;
        let _state = StateGuard::enter(base, base);
        let host = mock_host::MockHostGuard::new();
        let own_list = mock_host::new_mock_graphics_list();
        let own_fence = mock_host::new_mock_fence(Some(&host.graphics_state));
        let host_gfx_fence = host.fences[crate::queues::GRAPHICS].as_raw() as usize;
        let own_list_ptr = own_list.as_raw() as usize;
        host.set_fail_signal_fence(Some(host_gfx_fence));

        let pause = mock_host::ExecutePause::new(own_list_ptr);
        host.set_pause(Some(Arc::clone(&pause)));
        let deferred = Arc::new(AtomicBool::new(false));
        let res = std::thread::scope(|s| {
            let (host_ref, list_ref, fence_ref) = (&*host, &own_list, &own_fence);
            let handle = s.spawn(move || host_ref.run_own(list_ref, fence_ref, 1));
            pause.wait_entered();
            assert_eq!(registering_count(), 1);
            retire(FlagOnDrop(Arc::clone(&deferred)));
            pause.allow_proceed();
            let result = handle.join().expect("run_own thread");
            pause.assert_released();
            result
        });
        res.unwrap();
        assert_eq!(host.run_own_fence.load(Ordering::Acquire), 0);
        assert_window_idle();
        assert_eq!(STARTED.load(Ordering::SeqCst), base);
        assert_buries_at(&deferred, base, base + 1, "post-ExecuteCommandLists Signal failure");
        assert_eq!(retired_waiting(), 0);
        host.assert_no_unexpected_calls();
    }
}

#[test]
fn run_own_caller_signal_failure_stops_before_allocator_reuse() {
    // Isolate the process-wide, write-once failure reporter.
    const CHILD: &str = "RUN_OWN_CALLER_FAILURE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, "1")
            .status()
            .unwrap();
        // A distinct exit code also catches a filter that matched no tests.
        assert_eq!(status.code(), Some(42));
        return;
    }

    on_failure(|message| std::panic::panic_any(message.to_owned()));
    let _state = StateGuard::enter(60, 60);
    let host = mock_host::MockHostGuard::new();
    let list = mock_host::new_mock_graphics_list();
    let caller = mock_host::new_mock_fence(Some(&host.graphics_state));
    host.set_graphics_defer_signal(true);
    host.set_fail_signal_fence(Some(caller.as_raw() as usize));
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        host.run_own(&list, &caller, 1)
    }))
    .expect_err("neither Ok nor Err may return to the allocator pool");
    assert!(failure.downcast_ref::<String>().unwrap().contains("caller fence signal failed after execution"));
    let graphics = crate::queues::GRAPHICS;
    assert_eq!(host.run_own_fence.load(Ordering::Acquire), 1);
    assert_eq!(host.signalled[graphics].load(Ordering::Acquire), 1);
    // SAFETY: both mock fences are live and neither has completed.
    unsafe {
        assert_eq!(caller.GetCompletedValue(), 0);
        assert_eq!(host.fences[graphics].GetCompletedValue(), 0);
    }
    assert_window_idle();
    host.assert_no_unexpected_calls();
    std::process::exit(42);
}

#[test]
fn run_own_retries_host_mark_when_caller_fence_is_pending() {
    let _state = StateGuard::enter(80, 80);
    let host = mock_host::MockHostGuard::new();
    let list = mock_host::new_mock_graphics_list();
    let caller = mock_host::new_mock_fence(Some(&host.graphics_state));
    host.set_graphics_defer_signal(true);
    host.set_fail_signal_fence(Some(host.fences[crate::queues::GRAPHICS].as_raw() as usize));
    host.run_own(&list, &caller, 1).unwrap();
    assert_eq!(host.run_own_fence.load(Ordering::Acquire), 2);
    assert_eq!(host.signalled[crate::queues::GRAPHICS].load(Ordering::Acquire), 2);
    assert_window_idle();
    host.assert_no_unexpected_calls();
}

#[test]
fn run_own_followed_by_late_compute_submit_defers_finish_and_bury_until_graphics_fence_completes() {
    let _state = StateGuard::enter(30, 30);
    let _line = LineGuard::enter();
    let host = mock_host::MockHostGuard::new();
    host.set_graphics_defer_signal(true);

    let own_list = mock_host::new_mock_graphics_list();
    let own_fence = mock_host::new_mock_fence(Some(&host.graphics_state));
    let host_gfx_fence = host.fences[crate::queues::GRAPHICS].as_raw() as usize;
    let host_cmp_fence = host.fences[crate::queues::COMPUTE].as_raw() as usize;
    let own_list_ptr = own_list.as_raw() as usize;
    let own_fence_ptr = own_fence.as_raw() as usize;

    let pause = mock_host::ExecutePause::new(own_list_ptr);
    host.set_pause(Some(Arc::clone(&pause)));
    let deferred = Arc::new(AtomicBool::new(false));
    std::thread::scope(|s| {
        let (host_ref, list_ref, fence_ref) = (&*host, &own_list, &own_fence);
        let handle = s.spawn(move || host_ref.run_own(list_ref, fence_ref, 1));
        pause.wait_entered();
        retire(FlagOnDrop(Arc::clone(&deferred)));
        pause.allow_proceed();
        handle.join().expect("run_own thread").expect("run_own succeeds");
        pause.assert_released();
    });
    host.set_pause(None);
    assert_window_idle();
    assert_eq!(retired_waiting(), 1);
    assert_eq!(unsafe { host.fences[crate::queues::GRAPHICS].GetCompletedValue() }, 0);
    assert_eq!(host.signalled[crate::queues::GRAPHICS].load(Ordering::SeqCst), 1);
    assert_eq!(host.run_own_fence.load(Ordering::SeqCst), 1);
    assert!(!deferred.load(Ordering::SeqCst));

    // Next submission claiming `31` is a `late` async-compute submission.
    let (compute_submitted, sent) = host
        .submit(&[], true, false, crate::queues::COMPUTE, [0; 2])
        .expect("late compute submit");
    assert_eq!((sent.number, sent.queue, sent.fence, sent.after_graphics), (31, crate::queues::COMPUTE, 1, 1));
    assert_eq!((STARTED.load(Ordering::SeqCst), FINISHED.load(Ordering::SeqCst)), (31, 30));
    assert_eq!(unsafe { host.fences[crate::queues::COMPUTE].GetCompletedValue() }, 1);
    let flight = Flight {
        number: sent.number,
        queue: sent.queue,
        fence: sent.fence,
        after_graphics: sent.after_graphics,
        lists: Vec::new(),
        order: Vec::new(),
        card: sent.card,
        back: sent.back,
        closed: sent.closed,
        backs: sent.backs,
        touch: sent.touch,
        layers: sent.layers,
        sent_at: sent.sent_at,
    };
    assert_eq!(flight_wait(&flight, [0, 0]), (crate::queues::COMPUTE, 1));
    assert_eq!(flight_wait(&flight, [0, 1]), (crate::queues::GRAPHICS, 1));
    assert_eq!(flight_wait(&flight, [1, 1]), (crate::queues::COMPUTE, 1));

    // Partial prefix ahead of a held COMPUTE flight (`after_graphics == 1`) lands only the prefix.
    let empty_flight = |number, queue, fence, after_graphics| Flight {
        number,
        queue,
        fence,
        after_graphics,
        lists: Vec::new(),
        order: Vec::new(),
        card: None,
        back: Vec::new(),
        closed: Vec::new(),
        backs: Vec::new(),
        touch: None,
        layers: Default::default(),
        sent_at: flight.sent_at,
    };
    let mut dummy_written = 0u64;
    assert_eq!(
        next_landable(
            &[
                Late::Run(empty_flight(30, crate::queues::GRAPHICS, 0, 0)),
                Late::Write(
                    (&raw mut dummy_written) as usize,
                    crate::queue::Written::Value(1),
                    8,
                    0,
                ),
                Late::Run(empty_flight(31, flight.queue, flight.fence, flight.after_graphics)),
            ],
            [0, 1],
        ),
        Ok(2)
    );

    line().line.push(Late::Run(flight));
    drop(compute_submitted);

    let completed = host.fences.each_ref().map(|f| unsafe { f.GetCompletedValue() });
    assert_eq!(completed, [0, 1]);
    {
        let guard = line();
        assert_eq!(next_landable(&guard.line, [0, 0]), Err((crate::queues::COMPUTE, 1)));
        assert_eq!(next_landable(&guard.line, completed), Err((crate::queues::GRAPHICS, 1)));
    }
    let event = EventGuard(unsafe { CreateEventW(None, false, false, None) }.expect("create test event"));
    unsafe { host.fences[crate::queues::GRAPHICS].SetEventOnCompletion(1, event.0) }.expect("set graphics completion event");
    assert_eq!(unsafe { WaitForSingleObject(event.0, 0) }, WAIT_TIMEOUT);
    assert_eq!(FINISHED.load(Ordering::SeqCst), 30);
    bury(30);
    assert!(!deferred.load(Ordering::SeqCst));

    // Completing `run_own`'s graphics fence wakes `event`, unblocks `next_landable`, and buries.
    unsafe { host.fences[crate::queues::GRAPHICS].Signal(1) }.expect("complete graphics fence");
    assert_eq!(unsafe { WaitForSingleObject(event.0, 1000) }, WAIT_OBJECT_0);
    let completed = host.fences.each_ref().map(|f| unsafe { f.GetCompletedValue() });
    assert_eq!(completed, [1, 1]);
    let items: Vec<Late> = {
        let mut guard = line();
        assert_eq!(next_landable(&guard.line, completed), Ok(1));
        guard.line.drain(..1).collect()
    };
    host.relay_land(items, &mut None);
    assert_eq!((STARTED.load(Ordering::SeqCst), FINISHED.load(Ordering::SeqCst)), (31, 31));
    assert!(deferred.load(Ordering::SeqCst));
    assert_eq!(retired_waiting(), 0);
    assert_eq!(
        host.take_ops(),
        vec![
            mock_host::QueueOp::Execute(vec![own_list_ptr], true, 30, true),
            mock_host::QueueOp::Signal(own_fence_ptr, 1, true, 30, true),
            mock_host::QueueOp::Signal(host_gfx_fence, 1, true, 30, true),
        ]
    );
    assert_eq!(
        host.take_compute_ops(),
        vec![mock_host::QueueOp::Signal(host_cmp_fence, 1, false, 31, true)]
    );
    host.assert_no_unexpected_calls();
}
