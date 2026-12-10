//! The title's reactive mask for DLSS (`LARP_WATER_MASK`, on by default; `0` off).
//!
//! The title's FidelityFX upscale description names two masks beside colour, depth and motion
//! vectors: the reactive mask (`0xD8`) and the transparency and composition mask (`0x108`), both made
//! by its own mask pass ahead of the dispatch and stated in the layout that pass left them in. They
//! tell the upscaler where the picture is not to be trusted to its history: transparent and animated
//! surfaces such as water. FSR is handed both as the title names them (`crate::fsr`). DLSS was handed
//! neither, so its history kept building up where the title asked for the current frame: the blue
//! outline along everything in front of water that builds up within about a second (#270), which a
//! reset of the whole history every second hid at the cost of the world flickering.
//!
//! With the switch on, DLSS (Super Resolution and Ray Reconstruction alike) gets the reactive mask,
//! or the transparency and composition mask where the title names no reactive one, as
//! `DLSS.Input.Bias.Current.Color.Mask` (NGX's mask with the same meaning: 1 is the current frame's
//! colour alone, 0 the history as usual), per pixel instead of the whole frame. A mask the title
//! states without a compute read is moved for the evaluation and back, as FSR's are. Off, the
//! parameter is never set (byte for byte as before).
//!
//! Each dispatch's masks are said once (named or not, stated layout, host copy and its size and
//! format), for both upscalers: what the title passes.

use std::ffi::{CStr, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::core::Interface;

use crate::ffx;
use crate::object::This;

/// NGX's bias-current-colour mask (`NVSDK_NGX_Parameter_DLSS_Input_Bias_Current_Color_Mask`).
pub(crate) const BIAS_MASK: &CStr = c"DLSS.Input.Bias.Current.Color.Mask";

/// `FfxApiResource` places in `ffxDispatchDescUpscale`: the resource, its state 0x28 bytes on.
const REACTIVE: usize = 0xD8;
const COMPOSITION: usize = 0x108;
const STATE_AT: usize = 0x28;

/// The legacy D3D12 state a mask is read in by the evaluation (`NON_PIXEL_SHADER_RESOURCE`).
const READ: u32 = 0x40;

/// One mask of the title's: its resource object (null where none is named) and stated
/// `FfxApiResourceState`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mask {
    pub resource: This,
    pub state: u32,
}

/// The title's two masks, as its upscale description names them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TitleMasks {
    pub reactive: Mask,
    pub composition: Mask,
}

fn read<T: Copy>(desc: *const u8, offset: usize) -> T {
    // SAFETY: a field of the upscale description the title passed (`ffx_upscale.h`, 0x1B0 bytes).
    unsafe { desc.add(offset).cast::<T>().read_unaligned() }
}

/// The masks of the title's upscale description `desc`.
pub(crate) fn title_masks(desc: *const u8) -> TitleMasks {
    let mask = |at: usize| Mask { resource: read::<usize>(desc, at) as This, state: read(desc, at + STATE_AT) };
    TitleMasks { reactive: mask(REACTIVE), composition: mask(COMPOSITION) }
}

/// The switch's text: on unless `0`, `off` or `false`.
fn parse(value: Option<&str>) -> bool {
    !matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("0" | "off" | "false"))
}

/// `LARP_WATER_MASK` (read once).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse(std::env::var("LARP_WATER_MASK").ok().as_deref());
        if !on {
            tracing::info!("DLSS: the title's reactive mask is not handed over (LARP_WATER_MASK=0)");
        }
        on
    })
}

/// Which of the title's masks DLSS takes, by whether each is named with a host copy: the reactive
/// one first, else the transparency and composition one.
fn pick(reactive: bool, composition: bool) -> Option<Which> {
    if reactive {
        Some(Which::Reactive)
    } else if composition {
        Some(Which::Composition)
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Which {
    Reactive,
    Composition,
}

/// The legacy `(from, to)` transition a mask the title states as `state` takes for the
/// evaluation's read; none where the stated layout already holds a compute read.
fn plan(state: u32) -> Option<(u32, u32)> {
    (state & ffx::STATE_COMPUTE_READ == 0).then(|| (crate::fsr::legacy_state(state), READ))
}

/// The mask DLSS is handed for one evaluation.
pub(crate) struct Bias {
    title: This,
    /// The host copy, for the parameter.
    pub raw: *mut c_void,
    moved: Option<(u32, u32)>,
}

impl Bias {
    /// Moves the mask for the read, where the title states it otherwise (before the evaluation).
    pub(crate) fn before(&self, list: &crate::host::HostList) {
        if let Some((from, to)) = self.moved {
            crate::barriers::title_transition(list, self.title as usize, u32::MAX, from, to);
        }
    }

    /// Moves it back to the layout the title states (after the evaluation).
    pub(crate) fn after(&self, list: &crate::host::HostList) {
        if let Some((from, to)) = self.moved {
            crate::barriers::title_transition(list, self.title as usize, u32::MAX, to, from);
        }
    }
}

/// The mask DLSS gets on `list` with the switch on: the reactive mask, else the transparency and
/// composition one; none where the title names neither with a host copy, or the switch is off.
pub(crate) fn bias(list: &crate::host::HostList, masks: &TitleMasks) -> Option<Bias> {
    if !on() {
        return None;
    }
    let hosted = |m: &Mask| !m.resource.is_null() && crate::resource::host_side(m.resource).is_some();
    let mask = match pick(hosted(&masks.reactive), hosted(&masks.composition))? {
        Which::Reactive => masks.reactive,
        Which::Composition => masks.composition,
    };
    let host = crate::dlss::input_resource(list, mask.resource)?;
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        let which = if mask.resource == masks.reactive.resource { "reactive" } else { "transparency and composition" };
        tracing::info!(
            mask = which,
            "DLSS: the title's {which} mask handed over as its bias-current-colour mask, per pixel \
             (LARP_WATER_MASK; said once)"
        );
    }
    Some(Bias { title: mask.resource, raw: host.as_raw(), moved: plan(mask.state) })
}

/// Says once what the title passes as its masks (for either upscaler).
pub(crate) fn note(upscaler: &str, masks: &TitleMasks) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if SAID.swap(true, Relaxed) {
        return;
    }
    let describe = |m: &Mask| -> String {
        if m.resource.is_null() {
            return "none".to_owned();
        }
        let host = match crate::resource::host_resource(m.resource) {
            Some(t) => {
                // SAFETY: a live texture.
                let d = unsafe { t.GetDesc() };
                format!("{}x{} format {}", d.Width, d.Height, d.Format.0)
            }
            None => "no host copy".to_owned(),
        };
        format!("state {:#x}, {host}", m.state)
    };
    tracing::info!(
        upscaler,
        reactive = describe(&masks.reactive),
        transparency_composition = describe(&masks.composition),
        dlss_bias_mask = on(),
        "upscaler: the masks the title's first dispatch names (said once)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_reads() {
        assert!(parse(None));
        assert!(parse(Some("1")));
        assert!(parse(Some("")));
        assert!(!parse(Some("0")));
        assert!(!parse(Some(" OFF ")));
        assert!(!parse(Some("false")));
    }

    #[test]
    fn reactive_first() {
        assert_eq!(pick(true, true), Some(Which::Reactive));
        assert_eq!(pick(true, false), Some(Which::Reactive));
        assert_eq!(pick(false, true), Some(Which::Composition));
        assert_eq!(pick(false, false), None);
    }

    #[test]
    fn moved_only_without_compute_read() {
        assert_eq!(plan(ffx::STATE_COMPUTE_READ), None);
        assert_eq!(plan(ffx::STATE_PIXEL_COMPUTE_READ), None);
        // Left as the mask pass wrote it: unordered access, or a render target.
        assert_eq!(plan(ffx::STATE_UNORDERED_ACCESS), Some((0x8, READ)));
        assert_eq!(plan(1 << 8), Some((0x4, READ)));
    }

    #[test]
    fn masks_read_from_their_places() {
        let mut desc = [0u8; 0x1B0];
        desc[REACTIVE..REACTIVE + 8].copy_from_slice(&0x1234usize.to_le_bytes());
        desc[REACTIVE + STATE_AT..REACTIVE + STATE_AT + 4].copy_from_slice(&2u32.to_le_bytes());
        desc[COMPOSITION + STATE_AT..COMPOSITION + STATE_AT + 4].copy_from_slice(&0x100u32.to_le_bytes());
        let m = title_masks(desc.as_ptr());
        assert_eq!(m.reactive.resource as usize, 0x1234);
        assert_eq!(m.reactive.state, 2);
        assert!(m.composition.resource.is_null());
        assert_eq!(m.composition.state, 0x100);
    }
}
