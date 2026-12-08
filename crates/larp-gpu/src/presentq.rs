//! Local change: the window's presents on a direct queue of their own, at
//! high priority (`LARP_PRESENT_QUEUE=0` puts them back on the graphics queue).
//!
//! On the graphics queue a picture of frame generation's, due between two of
//! the title's frames, waited behind the title's next frame's work, and so
//! reached the screen whenever that work let it: generated and real pictures
//! 6 ms and 26 ms apart in turn instead of 16.7 at 30 fps doubled. Here the
//! swap chain is made on this queue, which runs as soon as what it shows has
//! been made.
//!
//! Order is as one queue had it, by fences both ways: before a Present this
//! queue waits for what the graphics queue was sent so far (the picture drawn
//! there), and before the graphics queue draws into a back buffer again it
//! waits for the presents sent here so far.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

pub(crate) struct PresentQueue {
    pub(crate) queue: ID3D12CommandQueue,
    /// Signalled on the graphics queue, waited for here.
    from_graphics: ID3D12Fence,
    /// Signalled here after each present, waited for on the graphics queue.
    presents: ID3D12Fence,
    /// The values last signalled on each (in that order), sent under the lock
    /// so a fence never steps back.
    sent: Mutex<(u64, u64)>,
}

// SAFETY: D3D12 queues and fences are free-threaded.
unsafe impl Send for PresentQueue {}
// SAFETY: as above.
unsafe impl Sync for PresentQueue {}

static MADE: OnceLock<Option<PresentQueue>> = OnceLock::new();
/// The window's swap chain was made on [`PresentQueue::queue`].
static IN_USE: AtomicBool = AtomicBool::new(false);

fn wanted() -> bool {
    std::env::var("LARP_PRESENT_QUEUE").map_or(true, |v| v.trim() != "0")
}

/// The queue to make the window's swap chain on, if one of its own is wanted
/// and could be made.
pub(crate) fn for_swap_chain(device: &ID3D12Device) -> Option<&'static PresentQueue> {
    MADE.get_or_init(|| {
        if !wanted() {
            return None;
        }
        // SAFETY: plain object creation.
        let made = unsafe {
            (|| -> windows::core::Result<PresentQueue> {
                let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
                    ..Default::default()
                })?;
                Ok(PresentQueue {
                    queue,
                    from_graphics: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                    presents: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                    sent: Mutex::new((0, 0)),
                })
            })()
        };
        match made {
            Ok(q) => {
                tracing::info!("presents: on a high-priority queue of their own, not behind the title's next frame");
                Some(q)
            }
            Err(e) => {
                tracing::warn!(error = %e, "presents: no queue of their own; on the graphics queue");
                None
            }
        }
    })
    .as_ref()
}

/// Whether the window's swap chain is on the queue of its own.
pub(crate) fn set_in_use(on: bool) {
    IN_USE.store(on, Ordering::Release);
}

/// The present queue, while the window's swap chain is on it.
pub(crate) fn get() -> Option<&'static PresentQueue> {
    if !IN_USE.load(Ordering::Acquire) {
        return None;
    }
    MADE.get().and_then(Option::as_ref)
}

impl PresentQueue {
    fn sent(&self) -> std::sync::MutexGuard<'_, (u64, u64)> {
        self.sent.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Before the graphics queue draws into a back buffer: it waits for the
    /// presents sent so far.
    pub(crate) fn graphics_after_presents(&self, graphics: &ID3D12CommandQueue) {
        let sent = self.sent();
        if sent.1 != 0 {
            // SAFETY: our fence and queue.
            if let Err(e) = unsafe { graphics.Wait(&self.presents, sent.1) } {
                tracing::warn!(error = %e, "presents: the graphics queue could not wait for them");
            }
        }
    }

    /// Before a present (or a list here that reads what the graphics queue
    /// made): this queue waits for what the graphics queue was sent so far.
    pub(crate) fn after_graphics(&self, graphics: &ID3D12CommandQueue) {
        let mut sent = self.sent();
        let value = sent.0 + 1;
        // SAFETY: our fences and queues.
        let waited = unsafe { graphics.Signal(&self.from_graphics, value).and_then(|()| self.queue.Wait(&self.from_graphics, value)) };
        match waited {
            Ok(()) => sent.0 = value,
            Err(e) => tracing::warn!(error = %e, "presents: could not wait for the graphics queue"),
        }
    }

    /// Right after a Present on this queue.
    pub(crate) fn presented(&self) {
        let mut sent = self.sent();
        let value = sent.1 + 1;
        // SAFETY: our fence and queue.
        match unsafe { self.queue.Signal(&self.presents, value) } {
            Ok(()) => sent.1 = value,
            Err(e) => tracing::warn!(error = %e, "presents: no signal behind a present"),
        }
    }

    /// Waits (bounded) until every present sent here has run: before the swap
    /// chain's buffers are made again or it is let go.
    pub(crate) fn idle(&self) {
        let value = self.sent().1;
        let until = Instant::now() + Duration::from_secs(2);
        // SAFETY: our fence.
        while unsafe { self.presents.GetCompletedValue() } < value && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// The swap chain's buffers may be written only on the queue it was made on
/// (elsewhere the device is removed, `DXGI_ERROR_ACCESS_DENIED`). The
/// present without frame generation draws on the graphics queue, so there it
/// draws into a picture of ours for the buffer ([`stand_in`]), copied into
/// the buffer here before the present ([`copy_and_present`]).
struct StandIn {
    texture: ID3D12Resource,
    made_for: (u64, u32, i32),
}

struct CopyList {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent: u64,
}

#[derive(Default)]
struct Copies {
    stand_ins: Vec<Option<StandIn>>,
    lists: Vec<CopyList>,
    fence: Option<ID3D12Fence>,
    sent: u64,
}

// SAFETY: D3D12 objects used under the lock.
unsafe impl Send for Copies {}

static COPIES: Mutex<Option<Copies>> = Mutex::new(None);

fn copies() -> std::sync::MutexGuard<'static, Option<Copies>> {
    COPIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The picture the present without frame generation draws into in place of
/// back buffer `index` (`back`): same size and format, at rest in the
/// common (present) state, as the buffer is.
pub(crate) fn stand_in(device: &ID3D12Device, index: u32, back: &ID3D12Resource) -> Option<ID3D12Resource> {
    // SAFETY: plain reads and object creation.
    unsafe {
        let desc = back.GetDesc();
        let key = (desc.Width, desc.Height, desc.Format.0);
        let mut guard = copies();
        let c = guard.get_or_insert_with(Copies::default);
        let i = index as usize;
        if c.stand_ins.len() <= i {
            c.stand_ins.resize_with(i + 1, || None);
        }
        if let Some(s) = c.stand_ins[i].as_ref().filter(|s| s.made_for == key) {
            return Some(s.texture.clone());
        }
        let mut made: Option<ID3D12Resource> = None;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let texture_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: desc.Width,
            Height: desc.Height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: desc.Format,
            SampleDesc: desc.SampleDesc,
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        if let Err(e) = device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &texture_desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut made,
        ) {
            tracing::warn!(error = %e, "presents: no picture to draw in for a back buffer");
            return None;
        }
        let texture = made?;
        if c.stand_ins[i].is_some() {
            // The old one may still be read by a copy here.
            if let Some(q) = get() {
                drop(guard);
                q.idle();
                guard = copies();
            }
        }
        let c = guard.get_or_insert_with(Copies::default);
        c.stand_ins[i] = Some(StandIn { texture: texture.clone(), made_for: key });
        Some(texture)
    }
}

impl PresentQueue {
    /// After the graphics queue was sent the list that drew `stand_in`: here,
    /// behind it, `stand_in` is copied into `back`, then `present` presents.
    pub(crate) fn copy_and_present(
        &self,
        device: &ID3D12Device,
        graphics: &ID3D12CommandQueue,
        back: &ID3D12Resource,
        stand_in: &ID3D12Resource,
        present: impl FnOnce(),
    ) {
        self.after_graphics(graphics);
        let copied = {
            let mut guard = copies();
            let c = guard.get_or_insert_with(Copies::default);
            // SAFETY: plain object creation, a list of ours recorded and sent
            // on our queue once its last run has finished.
            unsafe {
                (|| -> windows::core::Result<()> {
                    if c.fence.is_none() {
                        c.fence = Some(device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?);
                    }
                    let fence = c.fence.clone().expect("made above");
                    let finished = fence.GetCompletedValue();
                    let index = match c.lists.iter().position(|l| l.sent <= finished) {
                        Some(i) => i,
                        None => {
                            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                            let list: ID3D12GraphicsCommandList =
                                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                            list.Close()?;
                            c.lists.push(CopyList { allocator, list, sent: 0 });
                            c.lists.len() - 1
                        }
                    };
                    let value = c.sent + 1;
                    let l = &mut c.lists[index];
                    l.allocator.Reset()?;
                    l.list.Reset(&l.allocator, None)?;
                    l.list.ResourceBarrier(&[
                        crate::host::transition(stand_in, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE),
                        crate::host::transition(back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST),
                    ]);
                    l.list.CopyResource(back, stand_in);
                    l.list.ResourceBarrier(&[
                        crate::host::transition(stand_in, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON),
                        crate::host::transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT),
                    ]);
                    l.list.Close()?;
                    self.queue.ExecuteCommandLists(&[Some(l.list.cast()?)]);
                    self.queue.Signal(&fence, value)?;
                    l.sent = value;
                    c.sent = value;
                    Ok(())
                })()
            }
        };
        if let Err(e) = copied {
            tracing::warn!(error = %e, "presents: the picture could not be copied into the back buffer");
        }
        present();
        self.presented();
    }
}

/// [`PresentQueue::idle`] for the queue in use, if any.
pub(crate) fn idle() {
    if let Some(q) = get() {
        q.idle();
    }
}
