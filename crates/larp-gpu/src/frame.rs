//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! shortcut: event offsets are ignored (every event is at the tick); tie
//! the clock to presentation if a title paces by them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
const SIXTIETH: Duration = Duration::from_micros(16_667);

const UNPACED: Duration = Duration::from_micros(1);
static MENU_PROBE: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();

pub fn install_menu_probe(probe: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = MENU_PROBE.set(Box::new(probe));
}

struct Clock {
    gameplay_interval: Duration,
    start: Instant,
    interval: Duration,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static FRAME: AtomicU64 = AtomicU64::new(0);
/// When the last frame began, for even pacing ([`even_pacing`]).
static LAST_BEGIN: Mutex<Option<Instant>> = Mutex::new(None);

/// `LARP_EVEN_PACING=1`: frames begin at least one interval apart, never
/// sooner to catch up (see [`wait`]). Off unless set. (Zelbrad/VIda-LARP 6426a77.)
fn even_pacing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = larp_core::switch::on("LARP_EVEN_PACING");
        if on {
            tracing::info!("frame pacing: even (a frame begins at least one interval after the last, never sooner to catch up)");
        }
        on
    })
}

/// The title's frame-rate cap as the least frame interval, in microseconds
/// (0: none known). The title makes the interval it asks for from the cap
/// and the output's refresh, and ours is one mode of 60 Hz (`dxgi.rs`): a
/// cap of 40, which 60 Hz does not divide, came out as frames 16.7 ms
/// apart (one run on a 164 Hz screen: 54 frames a second with the cap at
/// 40). The cap is held here instead, as a floor under the title's own
/// interval, so a longer one it asks for (30 a second) still stands.
static CAP_US: AtomicU64 = AtomicU64::new(0);

/// The frame-rate cap the title's settings now hold, in frames a second
/// (`larp_hle::settings` at every apply); 0 or less: none.
pub fn set_cap(fps: f64) {
    let us = cap_us(fps);
    if CAP_US.swap(us, Ordering::Relaxed) != us {
        tracing::info!(fps, us, "frame interval: the frame-rate cap keeps frames at least this far apart");
        // A cap changed while the title runs (F10) paces at once, not at the
        // title's next interval (as v1.3.1-rc.4 #3563 / #3556 do).
        let first = LAST.iter().map(|t| t.load(Ordering::Relaxed)).max().unwrap_or(0);
        if let Some(c) = clock().as_mut()
            && c.interval != UNPACED
        {
            let interval = paced(c.gameplay_interval);
            if interval != c.interval {
                c.first = first;
                c.start = Instant::now();
                c.interval = interval;
            }
        }
    }
}

fn cap_us(fps: f64) -> u64 {
    if fps.is_finite() && fps >= 1.0 { (1_000_000.0 / fps).round() as u64 } else { 0 }
}

/// The interval frames are paced at when the title asks for `asked`.
fn paced(asked: Duration) -> Duration {
    paced_with(asked, CAP_US.load(Ordering::Relaxed))
}

fn paced_with(asked: Duration, cap_us: u64) -> Duration {
    if cap_us == 0 || asked == UNPACED { asked } else { asked.max(Duration::from_micros(cap_us)) }
}

fn clock() -> std::sync::MutexGuard<'static, Option<Clock>> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let interval = match length {
        0 => SIXTIETH,
        us => Duration::from_micros(u64::from(us)),
    };
    tracing::info!(?interval, "frame interval: asked by the title");
    // A new interval starts from now, after the last tick handed out.
    let first = LAST
        .iter()
        .map(|t| t.load(Ordering::Relaxed))
        .max()
        .unwrap_or(0);
    let mut clock = clock();
    let menu_open = clock.as_ref().is_some_and(|clock| clock.interval == UNPACED);
    *clock = Some(Clock {
        gameplay_interval: interval,
        start: Instant::now(),
        interval: if menu_open { UNPACED } else { paced(interval) },
        first,
    });
    S_OK
}

/// The clock's interval now (a sixtieth before the title set one).
fn clock_interval() -> Duration {
    clock().as_ref().map_or(SIXTIETH, |c| c.interval)
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// Frames begun so far (frame waits that ended).
pub fn current() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// Per event kind (origin, vblank, flip and later kinds): the last tick a
/// wait for it ended on.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn last(kind: u32) -> &'static AtomicU64 {
    &LAST[(kind as usize).min(LAST.len() - 1)]
}

/// The next tick after now and after the last one a wait for `kind` ended
/// on (an event happens once per tick: a wait woken a little early must not
/// let the next one end on the same tick), and how long until it.
fn next_tick(kind: u32) -> (u64, Duration, Duration) {
    let menu_open = (kind == ORIGIN)
        .then(|| MENU_PROBE.get().map(|probe| probe()))
        .flatten();
    let mut clock = clock();
    let c = clock.get_or_insert_with(|| Clock {
        gameplay_interval: SIXTIETH,
        start: Instant::now(),
        interval: SIXTIETH,
        first: 0,
    });
    if let Some(menu_open) = menu_open {
        let interval = if menu_open { UNPACED } else { paced(c.gameplay_interval) };
        if c.interval != interval {
            c.first = LAST.iter().map(|last| last.load(Ordering::Relaxed)).max().unwrap_or(0);
            c.start = Instant::now();
            c.interval = interval;
        }
    }
    let elapsed = c.start.elapsed().as_nanos();
    let interval = c.interval;
    let interval_ns = interval.as_nanos().max(1);
    let tick =
        (c.first + (elapsed / interval_ns + 1) as u64).max(last(kind).load(Ordering::Relaxed) + 1);
    let at = u128::from(tick - c.first) * interval_ns;
    (
        tick,
        Duration::from_nanos(at.saturating_sub(elapsed) as u64),
        interval,
    )
}
/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes. Ticks are absolute (start plus whole intervals), so
/// lateness never accumulates.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    larp_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    let sampled = Instant::now();
    let (mut tick, mut wait, interval) = next_tick(kind);
    let limit = Duration::from_millis(u64::from(timeout_ms));
    // A poll: its time is up before the clock's next tick can come.
    let _timed = crate::framewaits::call(if limit < interval {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    // A blocking wait for an event that has happened since the last wait
    // for it ended (a frame took longer than a tick) ends at once, on the
    // tick that passed: sleeping on to the next one cost 17 ms of every
    // 730 ms frame (one run: "2.0 frame waits sleeping 16.8 ms"). Polls (a
    // time-out shorter than a tick) answer as before.
    let even = origin && even_pacing() && limit >= clock_interval();
    if even {
        // Even pacing (`LARP_EVEN_PACING=1`): a frame begins one interval after the last one
        // began, or at once if it is late, but never sooner. On the grid a late frame is
        // followed by one begun at once to catch up (presents 14 ms apart after 45 ms ones at a
        // 33 ms cap), which frame generation shows as a judder.
        let begun = *LAST_BEGIN.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        wait = begun.map_or(Duration::ZERO, |b| (b + clock_interval()).saturating_duration_since(now));
    } else if limit >= wait
        && tick > last(kind).load(Ordering::Relaxed) + 1
    {
        tick -= 1;
        wait = Duration::ZERO;
    }
    crate::framewaits::slept(wait.min(limit).as_micros() as u64);
    let hr = if wait > limit {
        std::thread::sleep(limit);
        TIMEOUT
    } else {
        // Local change (from the gimzzy build, 525e72c): under DLSS frame
        // generation the title's frames must come on time, or the generated
        // ones between them show the camera's steps unevenly. Sleep short of
        // the deadline, then spin to it: a timer's late wake-up no longer
        // moves the frame.
        if !origin && !wait.is_zero() && crate::dlssfg::running() == Some(crate::dlssfg::Generator::Dlss) {
            let deadline = sampled + wait;
            let coarse = deadline.saturating_duration_since(Instant::now()).saturating_sub(Duration::from_micros(400));
            if !coarse.is_zero() {
                std::thread::sleep(coarse);
            }
            while Instant::now() < deadline {
                std::hint::spin_loop();
            }
        } else {
            std::thread::sleep(wait);
        }
        last(kind).fetch_max(tick, Ordering::Relaxed);
        if even {
            // The begin kept on the even schedule when on time (the sleep's few hundred
            // microseconds over do not add up), moved to now when late.
            let now = Instant::now();
            let mut begun = LAST_BEGIN.lock().unwrap_or_else(|e| e.into_inner());
            let target = begun.map_or(now, |b| b + clock_interval());
            *begun = Some(if now.saturating_duration_since(target) < Duration::from_millis(2) { target } else { now });
        }
        S_OK
    };
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, wait.min(limit).as_micros() as u64);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        larp_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        crate::cardmem::pressure_tick(frame);
        crate::stall::start();
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick,
        wait_us = wait.as_micros() as u64,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// Device method: no statistics are kept. The GDK reports unavailable records with S_FALSE.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_FALSE
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASKED_60: Duration = SIXTIETH;
    const ASKED_30: Duration = Duration::from_micros(33_333);

    #[test]
    fn a_cap_changed_while_the_title_runs_paces_at_once() {
        let saved_cap = CAP_US.load(Ordering::Relaxed);
        let saved = clock().take();
        *clock() = Some(Clock { gameplay_interval: ASKED_60, start: Instant::now(), interval: ASKED_60, first: 0 });
        set_cap(40.0);
        let now = clock().as_ref().map(|c| c.interval);
        set_cap(0.0);
        let after = clock().as_ref().map(|c| c.interval);
        *clock() = saved;
        CAP_US.store(saved_cap, Ordering::Relaxed);
        assert_eq!(now, Some(Duration::from_micros(25_000)));
        assert_eq!(after, Some(ASKED_60));
    }

    #[test]
    fn a_cap_of_40_paces_frames_25_ms_apart_when_the_title_asks_for_60() {
        assert_eq!(paced_with(ASKED_60, cap_us(40.0)), Duration::from_micros(25_000));
    }

    #[test]
    fn a_longer_interval_the_title_asks_for_stands() {
        assert_eq!(paced_with(ASKED_30, cap_us(40.0)), ASKED_30);
        assert_eq!(paced_with(ASKED_30, cap_us(60.0)), ASKED_30);
    }

    #[test]
    fn missing_frame_statistics_are_unavailable_and_leave_output_untouched() {
        let mut count = 1;
        let mut out = [0xa5; 64];
        let status = statistics(std::ptr::null(), 1, 0x11100, &mut count, out.as_mut_ptr());
        assert_eq!(status, S_FALSE);
        assert_eq!(count, 0);
        assert_eq!(out, [0xa5; 64]);
    }

    #[test]
    fn caps_of_30_and_60_change_nothing() {
        assert_eq!(paced_with(ASKED_30, cap_us(30.0)), ASKED_30);
        assert_eq!(paced_with(ASKED_60, cap_us(60.0)), ASKED_60);
    }

    #[test]
    fn no_cap_and_the_unpaced_menu_are_left_alone() {
        assert_eq!(paced_with(ASKED_60, cap_us(0.0)), ASKED_60);
        assert_eq!(paced_with(ASKED_60, cap_us(f64::NAN)), ASKED_60);
        assert_eq!(paced_with(UNPACED, cap_us(40.0)), UNPACED);
    }
}
