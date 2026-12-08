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

/// [`PresentQueue::idle`] for the queue in use, if any.
pub(crate) fn idle() {
    if let Some(q) = get() {
        q.idle();
    }
}
