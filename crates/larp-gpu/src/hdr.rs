//! The title's own HDR10 presentation (`LARP_HDR_NATIVE=1`; local change:
//! `LARP_HDR` is HDR from the title's SDR picture, `crate::planes`): queries the host display's HDR luminance
//! via `IDXGIOutput6::GetDesc1` for `XDisplayTryEnableHdrMode` and configures
//! the swap chain color space (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
//!
//! The settings' `hdr`, `hdr_paper_white` and `hdr_peak_nits` rows (F10 and
//! `settings.ini`) ask for the same things as the variables. A variable
//! wins over its row, and that is decided in one place for all three:
//! `larp_hle::settings` gives the `ask_*` functions here the variable's
//! value where one is set, else the row's. What was asked is then taken
//! first for all three ([`hdr_wanted`], [`nits_wanted`]); the variable is
//! read here only with nothing asked (a value the settings do not take,
//! the old `DARNER_*` names).
//!
//! Ported from Darner (`host/hdr.rs`, GPL-3.0-or-later).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_HDR_METADATA_HDR10, DXGI_HDR_METADATA_TYPE_HDR10, DXGI_HDR_METADATA_TYPE_NONE,
    DXGI_OUTPUT_DESC1, IDXGIFactory1, IDXGIOutput6, IDXGISwapChain3, IDXGISwapChain4,
};
use windows::core::Interface;

static HDR_ACTIVE: AtomicBool = AtomicBool::new(false);

/// What the settings ask of HDR10 output: 0 nothing, 1 off, 2 on.
static HDR_ASKED: AtomicU8 = AtomicU8::new(0);
/// The paper white the settings ask for, as an `f32`'s bits; 0 nothing.
static PAPER_WHITE_ASKED: AtomicU32 = AtomicU32::new(0);
/// The peak luminance the settings ask for, as an `f32`'s bits; 0 nothing
/// (the display's own).
static MAX_NITS_ASKED: AtomicU32 = AtomicU32::new(0);

/// The settings' `hdr` row: on, off, or `None` for the layer's default
/// (the variable, else off). The swap chain's colour space is chosen once
/// ([`display_info`]), so it is for the next start.
pub fn ask_hdr(on: Option<bool>) {
    HDR_ASKED.store(
        match on {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        Ordering::Relaxed,
    );
}

/// The settings' `hdr_paper_white` row, in nits; `None` for the default
/// (the variable, else 150). Live: the composer reads it at every present.
pub fn ask_paper_white(nits: Option<f32>) {
    PAPER_WHITE_ASKED.store(asked_bits(nits, PAPER_WHITE_RANGE), Ordering::Relaxed);
}

/// The settings' `hdr_peak_nits` row: the peak luminance the title is told
/// the display has, which its own tone mapping aims at; `None` for the
/// display's own (the variable, else what DXGI reports). Read once
/// ([`display_info`]), so it is for the next start.
pub fn ask_max_nits(nits: Option<f32>) {
    MAX_NITS_ASKED.store(asked_bits(nits, MAX_NITS_RANGE), Ordering::Relaxed);
}

const PAPER_WHITE_RANGE: (f32, f32) = (80.0, 500.0);
const MAX_NITS_RANGE: (f32, f32) = (200.0, 10_000.0);

/// A value asked for as kept in its atomic: within `range`, 0 for none or
/// one that is not a number.
fn asked_bits(nits: Option<f32>, range: (f32, f32)) -> u32 {
    match nits {
        Some(v) if v.is_finite() => v.clamp(range.0, range.1).to_bits(),
        _ => 0,
    }
}

/// What [`asked_bits`] kept.
fn asked_nits(bits: u32) -> Option<f32> {
    (bits != 0).then(|| f32::from_bits(bits))
}

/// A number of nits: what the settings ask (the variable's value where one
/// is set, else the row's), else the variable as read here, as
/// [`hdr_wanted`] decides on and off.
fn nits_wanted(asked: Option<f32>, env: Option<f32>) -> Option<f32> {
    asked.or(env)
}

/// The peak a `LARP_HDR_MAX_NITS` value gives: none for one that is not a
/// number, else the number within 200..=10000.
fn env_max_nits(value: Option<&str>) -> Option<f32> {
    value
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|n| n.clamp(MAX_NITS_RANGE.0, MAX_NITS_RANGE.1))
}

/// Whether HDR10 output is on: what the settings ask (0 nothing, 1 off,
/// 2 on), else the variable.
fn hdr_wanted(asked: u8, env_on: bool) -> bool {
    match asked {
        1 => false,
        2 => true,
        _ => env_on,
    }
}

/// Whether the title's own HDR10 output was opted in, by `LARP_HDR_NATIVE=1`
/// or the settings' `hdr` row (local change: not in this build's F10).
/// Never with `LARP_HDR` (HDR of ours, from the SDR picture): the title
/// then stays in SDR, which that needs.
pub fn hdr_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    let env_on = *ON.get_or_init(|| {
        std::env::var("LARP_HDR_NATIVE").is_ok_and(|v| asked_on(&v))
            || std::env::var("DARNER_HDR").is_ok_and(|v| asked_on(&v))
    });
    hdr_wanted(HDR_ASKED.load(Ordering::Relaxed), env_on) && !crate::planes::hdr_wanted()
}

/// Whether a `LARP_HDR` value asks for HDR10: `1`, the spaces around it
/// left out (a cmd line's `set LARP_HDR=1 && ...` leaves `1 `, which kept
/// HDR off with nothing said), as `LARP_HDR_PAPER_WHITE` is read.
fn asked_on(value: &str) -> bool {
    value.trim() == "1"
}

#[cfg(test)]
mod tests {
    use super::{
        HDR_ASKED, MAX_NITS_RANGE, PAPER_WHITE_RANGE, ask_hdr, asked_bits, asked_nits, asked_on, env_max_nits, env_paper_white,
        hdr_wanted, nits_wanted,
    };
    use std::sync::atomic::Ordering;

    #[test]
    fn the_settings_row_has_the_last_word_on_hdr_and_nothing_asked_leaves_the_variable() {
        assert!(!hdr_wanted(0, false), "off by default");
        assert!(hdr_wanted(0, true));
        assert!(!hdr_wanted(1, true));
        assert!(hdr_wanted(2, false));
    }

    #[test]
    fn on_off_paper_white_and_peak_are_decided_the_same_way() {
        // What the settings ask goes first for each (they hand over the
        // variable's value where one is set), the variable read here last.
        assert_eq!(nits_wanted(Some(203.0), Some(150.0)), Some(203.0));
        assert_eq!(nits_wanted(None, Some(150.0)), Some(150.0));
        assert_eq!(nits_wanted(None, None), None);
        for (asked, env) in [(Some(true), false), (Some(false), true), (None, true), (None, false)] {
            let code = match asked {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            };
            let nits = nits_wanted(asked.map(|on| if on { 1.0 } else { 0.0 }), Some(if env { 1.0 } else { 0.0 }));
            assert_eq!(hdr_wanted(code, env), nits == Some(1.0), "asked {asked:?}, variable {env}");
        }
    }

    #[test]
    fn the_peak_variable_is_a_number_within_its_range_or_nothing() {
        assert_eq!(env_max_nits(None), None);
        assert_eq!(env_max_nits(Some("bright")), None);
        assert_eq!(env_max_nits(Some("NaN")), None);
        assert_eq!(env_max_nits(Some(" 1450 ")), Some(1450.0));
        assert_eq!(env_max_nits(Some("50")), Some(200.0));
        assert_eq!(env_max_nits(Some("99999")), Some(10_000.0));
    }

    #[test]
    fn the_hdr_row_is_kept_as_asked_for_the_one_read_at_the_titles_question() {
        // `larp_hle::settings::load` asks before a title thread runs; the
        // title's question (`display_info`) reads this once.
        ask_hdr(Some(true));
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 2);
        ask_hdr(Some(false));
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 1);
        ask_hdr(None);
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_value_asked_for_is_kept_within_its_range_and_none_is_none() {
        assert_eq!(asked_nits(asked_bits(None, PAPER_WHITE_RANGE)), None);
        assert_eq!(asked_nits(asked_bits(Some(f32::NAN), PAPER_WHITE_RANGE)), None);
        assert_eq!(asked_nits(asked_bits(Some(203.0), PAPER_WHITE_RANGE)), Some(203.0));
        assert_eq!(asked_nits(asked_bits(Some(20.0), PAPER_WHITE_RANGE)), Some(80.0));
        assert_eq!(asked_nits(asked_bits(Some(900.0), PAPER_WHITE_RANGE)), Some(500.0));
        assert_eq!(asked_nits(asked_bits(Some(1500.0), MAX_NITS_RANGE)), Some(1500.0));
        assert_eq!(asked_nits(asked_bits(Some(50.0), MAX_NITS_RANGE)), Some(200.0));
        assert_eq!(asked_nits(asked_bits(Some(1e9), MAX_NITS_RANGE)), Some(10_000.0));
    }

    #[test]
    fn the_paper_white_is_150_unless_the_variable_says_a_number() {
        assert_eq!(env_paper_white(None), 150.0);
        assert_eq!(env_paper_white(Some("abc")), 150.0);
        assert_eq!(env_paper_white(Some("NaN")), 150.0);
        assert_eq!(env_paper_white(Some(" 203 ")), 203.0);
        assert_eq!(env_paper_white(Some("50")), 80.0);
        assert_eq!(env_paper_white(Some("2000")), 500.0);
    }

    #[test]
    fn hdr10_metadata_encodes_bt2020_primaries_and_monitor_luminance() {
        let m = super::hdr10_metadata([0.0005, 1015.4, 600.0]);
        assert_eq!(m.RedPrimary, [35_400, 14_600]);
        assert_eq!(m.GreenPrimary, [8_500, 39_850]);
        assert_eq!(m.BluePrimary, [6_550, 2_300]);
        assert_eq!(m.WhitePoint, [15_635, 16_450]);
        assert_eq!(m.MaxMasteringLuminance, 1015);
        assert_eq!(m.MinMasteringLuminance, 5);
        assert_eq!(m.MaxContentLightLevel, 1015);
        assert_eq!(m.MaxFrameAverageLightLevel, 600);
    }

    #[test]
    fn the_picture_is_mastered_for_the_peak_it_rolls_off_to() {
        use super::mastered_for;
        // The peak is the picture's, whatever the display says of itself.
        assert_eq!(mastered_for(1000.0, Some([0.0005, 250.0])), [0.0005, 1000.0, 250.0]);
        // A frame's average is never above its brightest pixel.
        assert_eq!(mastered_for(400.0, Some([0.01, 800.0])), [0.01, 400.0, 400.0]);
        for unsaid in [None, Some([0.0, 0.0]), Some([f32::NAN, f32::NAN])] {
            assert_eq!(mastered_for(1000.0, unsaid), [0.001, 1000.0, 1000.0]);
        }
    }

    #[test]
    fn hdr_is_asked_for_by_1_with_spaces_around_it() {
        // `set LARP_HDR=1 && larp.exe ...` in cmd leaves `1 `.
        for v in ["1", "1 ", " 1", "\t1\r\n"] {
            assert!(asked_on(v), "{v:?} asks for HDR");
        }
        for v in ["", "0", " 0 ", "10", "on"] {
            assert!(!asked_on(v), "{v:?} does not");
        }
    }
}

/// Whether the swap chain is currently presenting in HDR10 (PQ / BT.2020).
pub fn hdr_active() -> bool {
    HDR_ACTIVE.load(Ordering::Relaxed)
}

/// The paper white a `LARP_HDR_PAPER_WHITE` value gives: 150 for none or
/// one that is not a number, else the number within 80..=500.
fn env_paper_white(value: Option<&str>) -> f32 {
    value
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(150.0)
        .clamp(PAPER_WHITE_RANGE.0, PAPER_WHITE_RANGE.1)
}

/// SDR UI paper white brightness in nits on an HDR10 output: the settings'
/// `hdr_paper_white` row, else `LARP_HDR_PAPER_WHITE` (80..=500), else 150.
pub fn paper_white() -> f32 {
    static NITS: OnceLock<f32> = OnceLock::new();
    let env = || {
        *NITS.get_or_init(|| {
            let value = std::env::var("LARP_HDR_PAPER_WHITE").or_else(|_| std::env::var("DARNER_HDR_PAPER_WHITE")).ok();
            env_paper_white(value.as_deref())
        })
    };
    asked_nits(PAPER_WHITE_ASKED.load(Ordering::Relaxed)).unwrap_or_else(env)
}

fn output_desc() -> Option<DXGI_OUTPUT_DESC1> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let adapter = factory.EnumAdapters1(0).ok()?;
        let output = adapter.EnumOutputs(0).ok()?;
        let output6: IDXGIOutput6 = output.cast().ok()?;
        output6.GetDesc1().ok()
    }
}

/// Host display HDR luminance `[min, max, max_full_frame]` in nits when
/// `LARP_HDR=1` and the Windows display is in HDR mode.
pub fn display_info() -> Option<[f32; 3]> {
    static INFO: OnceLock<Option<[f32; 3]>> = OnceLock::new();
    *INFO.get_or_init(|| {
        if !hdr_enabled() {
            return None;
        }
        let Some(d) = output_desc() else {
            tracing::warn!("HDR: could not query DXGI output; falling back to SDR");
            return None;
        };
        tracing::info!(
            asked_by = if HDR_ASKED.load(Ordering::Relaxed) == 2 { "the settings (the hdr row, or LARP_HDR through it)" } else { "the variable" },
            color_space = d.ColorSpace.0,
            min_nits = d.MinLuminance,
            max_nits = d.MaxLuminance,
            max_full_nits = d.MaxFullFrameLuminance,
            "HDR display output queried via DXGI"
        );
        if d.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
            tracing::warn!(
                color_space = d.ColorSpace.0,
                "HDR: Windows display is not in HDR mode; falling back to SDR"
            );
            return None;
        }
        let env_max = std::env::var("LARP_HDR_MAX_NITS").or_else(|_| std::env::var("DARNER_HDR_MAX_NITS")).ok();
        let override_max = nits_wanted(asked_nits(MAX_NITS_ASKED.load(Ordering::Relaxed)), env_max_nits(env_max.as_deref()));
        let min = if d.MinLuminance > 0.0 && d.MinLuminance.is_finite() {
            d.MinLuminance
        } else {
            0.001
        };
        let mut max = if d.MaxLuminance > 100.0 && d.MaxLuminance.is_finite() {
            d.MaxLuminance
        } else {
            1000.0
        };
        let mut max_full = if d.MaxFullFrameLuminance > 100.0 && d.MaxFullFrameLuminance.is_finite() {
            d.MaxFullFrameLuminance
        } else {
            max
        };
        if let Some(m) = override_max {
            max = m;
            max_full = max_full.min(m);
        }
        Some([min, max, max_full])
    })
}

/// Whether the swap chain tells the display what the HDR10 picture was
/// mastered for (`LARP_HDR_METADATA=0` tells it nothing).
fn metadata_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| larp_core::switch::asked("LARP_HDR_METADATA") != Some(false))
}

/// HDR10 static metadata (SMPTE ST 2086) for a picture mastered for
/// `[min, max, max_full_frame]` nits: BT.2020 primaries, D65 white, the peak
/// as the brightest pixel and the full-frame peak as the brightest frame
/// average.
fn hdr10_metadata(lum: [f32; 3]) -> DXGI_HDR_METADATA_HDR10 {
    let xy = |x: f32, y: f32| [(x * 50_000.0).round() as u16, (y * 50_000.0).round() as u16];
    let nits16 = |v: f32| v.round().clamp(1.0, f32::from(u16::MAX)) as u16;
    DXGI_HDR_METADATA_HDR10 {
        RedPrimary: xy(0.708, 0.292),
        GreenPrimary: xy(0.170, 0.797),
        BluePrimary: xy(0.131, 0.046),
        WhitePoint: xy(0.3127, 0.3290),
        MaxMasteringLuminance: lum[1].round().max(1.0) as u32,
        MinMasteringLuminance: (lum[0] * 10_000.0).round().max(0.0) as u32,
        MaxContentLightLevel: nits16(lum[1]),
        MaxFrameAverageLightLevel: nits16(lum[2].min(lum[1])),
    }
}

/// Gives `swap_chain` the metadata of a picture mastered for `lum`, or takes
/// it away (`None`).
fn set_metadata(swap_chain: &IDXGISwapChain3, lum: Option<[f32; 3]>) {
    if !metadata_on() {
        return;
    }
    let Ok(chain) = swap_chain.cast::<IDXGISwapChain4>() else {
        return;
    };
    let result = match lum {
        Some(lum) => {
            let meta = hdr10_metadata(lum);
            // SAFETY: plain integers without padding, alive through the call.
            let bytes = unsafe {
                std::slice::from_raw_parts((&raw const meta).cast::<u8>(), size_of::<DXGI_HDR_METADATA_HDR10>())
            };
            // SAFETY: our swap chain, and the struct DXGI takes for this type.
            unsafe { chain.SetHDRMetaData(DXGI_HDR_METADATA_TYPE_HDR10, Some(bytes)) }
        }
        // SAFETY: our swap chain; this type has no data.
        None => unsafe { chain.SetHDRMetaData(DXGI_HDR_METADATA_TYPE_NONE, None) },
    };
    match (result, lum) {
        (Ok(()), Some(lum)) => tracing::info!(
            min_nits = lum[0],
            max_nits = lum[1],
            max_full_nits = lum[2],
            "HDR10: the display told what the picture was mastered for"
        ),
        (Ok(()), None) => {}
        (Err(e), _) => tracing::warn!(error = %e, "HDR10: SetHDRMetaData not taken"),
    }
}

/// The peak last told of the HDR10 picture of ours ([`tell_peak`]), as an
/// `f32`'s bits; 0 none.
static PEAK_TOLD: AtomicU32 = AtomicU32::new(0);

/// Local change: tells the display the peak that the HDR10 picture of ours
/// (`crate::planes`) rolls off to. Called at every present under it; does
/// something only when the peak changed (F10 "HDR peak brightness") or the
/// swap chain's buffers were made anew.
pub(crate) fn tell_peak(swap_chain: &IDXGISwapChain3) {
    let peak = crate::planes::hdr_peak();
    if PEAK_TOLD.swap(peak.to_bits(), Ordering::Relaxed) == peak.to_bits() {
        return;
    }
    // SAFETY: our swap chain; the output is asked only for what it is.
    let desc = unsafe { swap_chain.GetContainingOutput() }
        .and_then(|o| o.cast::<IDXGIOutput6>())
        .and_then(|o| unsafe { o.GetDesc1() })
        .ok();
    set_metadata(swap_chain, Some(mastered_for(peak, desc.map(|d| [d.MinLuminance, d.MaxFullFrameLuminance]))));
}

/// `[min, max, max_full_frame]` nits of a picture whose highlights go to
/// `peak`, on a display whose darkest and brightest whole frames are `display`
/// (a value it does not say: 0.001 and the peak).
fn mastered_for(peak: f32, display: Option<[f32; 2]>) -> [f32; 3] {
    let [min, full] = display.unwrap_or_default();
    let min = if min.is_finite() && min > 0.0 { min } else { 0.001 };
    let full = if full.is_finite() && full > 100.0 { full } else { peak };
    [min, peak, full.min(peak)]
}

/// Configures the swap chain color space for HDR10 when `LARP_HDR=1` is active
/// and the back buffer is 10-bit (`DXGI_FORMAT_R10G10B10A2_UNORM`), with the
/// metadata that goes with it.
pub(crate) fn apply_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    // Local change: HDR10 of ours (`crate::planes`) keeps its colour space.
    if crate::planes::hdr() {
        if format == DXGI_FORMAT_R10G10B10A2_UNORM {
            // SAFETY: our swap chain.
            let _ = unsafe { swap_chain.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) };
            // (these buffers have been told nothing)
            PEAK_TOLD.store(0, Ordering::Relaxed);
            tell_peak(swap_chain);
        }
        return;
    }
    let lum = display_info();
    let want_hdr = lum.is_some() && format == DXGI_FORMAT_R10G10B10A2_UNORM;
    let cs = if want_hdr {
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
    } else {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
    };
    let ok = unsafe { swap_chain.SetColorSpace1(cs) }.is_ok();
    let was_hdr = HDR_ACTIVE.swap(want_hdr && ok, Ordering::Relaxed);
    if want_hdr && ok {
        set_metadata(swap_chain, lum);
    } else if was_hdr {
        set_metadata(swap_chain, None);
    }
    if want_hdr {
        if ok {
            tracing::info!("swap chain: HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) active");
        } else {
            tracing::warn!("swap chain: SetColorSpace1(HDR10) failed; presenting SDR");
        }
    }
}
