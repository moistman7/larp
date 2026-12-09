//! RT Ultra: the title's ray-traced reflections, global illumination and local shadows tuned in its
//! own globals, natively (after sov87's larp-rt-ultra 2.0.0, GPL-3.0-or-later, its implementation
//! guide's map of the retail build: PE TimeDateStamp 0x6AF783D4, BLAKE3 b99f876b).
//!
//! The fixes and the look are apart:
//! - **fixes, always:** the Q3 guards below (NaN vectors, the full-res reflection switch, the double
//!   free at the reflections' teardown), and in `crate::settings` the sun's ray-traced shadows at
//!   Medium at least and the local shadows' boot pool guard;
//! - **experimental ray tracing** (`LARP_RT_EXPERIMENTAL=1`): Q2+ (the high tier with the ultra
//!   tier's clean upgrades), and global illumination Ultra as 2.0's **full-resolution Q3**: full-res
//!   reflections through the title's direct path, with the screen probes at 32, 16 or 8 pixels
//!   (`LARP_RT_Q3_PROBES`, 32 by default: 8 is the raw tier's, sixteen times the tiles);
//! - **the tuning presets** (`LARP_RT_ULTRA`): the live values below, on their own.
//!
//! In detail:
//! - the **Q3 guards**, always (bug fixes, not a look): the ultra tier's row holds `[1, 1, 1, 1]` in
//!   five vectors from which its reflection constants take `1 / (e1 - e0)`, unguarded: NaN. They
//!   are made `[1, 2]` (+0x60, +0x70) and `[0, 0.25]` (+0x80..+0xA0), the high tier's ranges, before
//!   the title reads them, and their live copies are watched each frame. The reflections' upscale
//!   switch (+0x6B4DF58) is kept at 0 (full-res direct) while the ultra tier runs and 1 (half-res
//!   2x upscaler) below it: the upscaler read Q3's full-res target as half-res, the 8 x 8 blue and
//!   purple dot grid on cars and metal. The teardown of the reflections' tile lists (+0x358D170)
//!   frees two aliased arrays twice at Q3; the aliased slots are cleared before it runs;
//! - **Q2+**, with experimental ray tracing on: the high tier takes 32 screen-space march steps and a
//!   32 probe radiance atlas, keeping its own roughness range (+0x70; 1.x raised it, the 16 x 16
//!   bright squares);
//! - **full-res Q3**, with experimental ray tracing on: the ultra tier's row takes the chosen probe
//!   spacing and 2 spatial passes in place of 16, and the probes' sticky spacing clamp (+0x6B4DC88,
//!   which only ever shrinks) is set again before each reflections reset;
//! - the **live tuning** of the preset, written every frame (the title's timecycle and reflection
//!   reset write some of them again): the reflections' denoiser, its temporal ramp, sample cap,
//!   blend and trace distance; the screen probes' and radiance cache's hysteresis and update rate.
//!
//! `LARP_RT_ULTRA`: `off` (the default: the fixes only), `crisp` (2.0's default: a 2-pass reflection
//! denoiser, neither the console's smear nor raw speckle), `raw` (2.0's raw bypass: every denoiser of
//! the title's reflections off, 1 sample straight to DLSS; `rr` is the same), `max` (1.x's high-end
//! values), `auto` (`raw` while DLSS Ray Reconstruction runs, else `crisp`). Every place is checked
//! for the retail build's stock value first; any mismatch leaves that part off, said in the log.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};

// The title's ray-tracing quality table (stride 0x100) and its high (Q2) and ultra (Q3) rows.
const Q2: usize = 0x06B4_D960;
const Q3: usize = 0x06B4_DA60;
const Q3_PROBE_SPACING: usize = Q3; // i32
const Q3_PROBE_MULT: usize = Q3 + 0x04; // i32
const Q3_PROBE_SCALE: usize = Q3 + 0x0C; // f32
const Q3_CAPS: [usize; 3] = [Q3 + 0x2C, Q3 + 0x30, Q3 + 0x38]; // i32: two caps, the spatial passes
const Q3_ROUGH: [usize; 2] = [Q3 + 0x60, Q3 + 0x70];
const Q3_REMAP: [usize; 3] = [Q3 + 0x80, Q3 + 0x90, Q3 + 0xA0];
// The reflection reset's live copies of Q+0x60.. (roughness) and Q+0x80.. (remap).
const LIVE_ROUGH: [usize; 3] = [0x06B4_DF70, 0x06B4_DF80, 0x06B4_DF90];
const LIVE_REMAP: [usize; 3] = [0x0876_E160, 0x0876_E170, 0x0876_E180];
// The active global illumination tier (written by the reflections reset), the upscale switch, the
// probes' active spacing and their sticky clamp.
const GI_TIER: usize = 0x06B4_DEF4; // i32
const SR_UPSCALE: usize = 0x06B4_DF58; // u8: 1 half-res 2x upscaler, 0 full-res direct
const PROBE_CLAMP: usize = 0x06B4_DC88; // i32
// The reflections' tile buffers and views, two aliased pairs of [u64; 3].
const TILE_BUF_A: usize = 0x0876_E640;
const TILE_VIEW_A: usize = 0x0876_E660;
const TILE_BUF_B: usize = 0x0876_E680;
const TILE_VIEW_B: usize = 0x0876_E6A0;
// The reflections' reset and teardown, with their first instructions.
const SR_RESET: usize = 0x01EE_A9E0;
/// push rbp ; push r15 ; push r14 ; push r13
const SR_RESET_ENTRY: [u8; 7] = [0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55];
const SR_DESTROY: usize = 0x0358_D170;
/// push r15 ; push r14 ; push r13 ; push r12 ; push rsi ; push rdi ; push rbp ; push rbx ; sub rsp, 0x28
const SR_DESTROY_ENTRY: [u8; 16] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28];
// Stochastic reflections.
const SR_MIN_ALPHA2: usize = 0x06B4_DF00; // f32[2], read as one qword
const SR_CAP1: usize = 0x06B4_DF18; // i32
const SR_CAP2: usize = 0x06B4_DF1C; // i32
const SR_DENOISE: usize = 0x06B4_DF28; // u8
const SR_MIN_BLEND: usize = 0x06B4_DF40; // f32
const SR_RAMP: usize = 0x06B4_DF48; // f32
const SR_TRACE4: usize = 0x06B4_E010; // f32[4]
const SR_SPATIAL: usize = 0x06B4_E030; // i32
// RT global illumination: screen probes, radiance cache.
const GI_SCREEN_WEIGHT: usize = 0x06B4_DC94;
const GI_SCREEN_HYST: usize = 0x06B4_DC98;
const GI_HYST1: usize = 0x06B4_DD94;
const GI_HYST2: usize = 0x06B4_DD9C;
const GI_ITERS: usize = 0x06B4_DE20; // i32
const GI_BATCH: usize = 0x06B4_DE24; // u32
const GI_HYST3: usize = 0x06B4_DE28;
// RT local shadows.
const LS_BLEND: usize = 0x06B5_31DC;
const LS_BASE1: usize = 0x06B5_321C;
const LS_BASE2: usize = 0x06B5_3224;

const STOCK_MIN_ALPHA2: [f32; 2] = [0.025, 0.05];
const STOCK_TRACE4: [f32; 4] = [75.0, 150.0, 75.0, 75.0];
const STOCK_LS: [f32; 3] = [1.0, 0.25, 0.75];
/// The high tier's ranges, finite in `1 / (e1 - e0)`, for the ultra tier's degenerate vectors.
const SAFE_ROUGH: [f32; 4] = [1.0, 2.0, 1.0, 1.0];
const SAFE_REMAP: [f32; 4] = [0.0, 0.25, 0.0, 0.0];

/// One preset's live values.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tune {
    denoise: bool,
    spatial: i32,
    cap: i32,
    ramp: f32,
    min_blend: f32,
    min_alpha_scale: f32,
    trace_scale: f32,
    screen_hyst: f32,
    screen_weight: f32,
    hyst: [f32; 3],
    iters: i32,
    batch: u32,
    ls: [f32; 3],
}

/// 2.0's default: a 2-pass reflection denoiser, fast global illumination.
const CRISP: Tune = Tune {
    denoise: true,
    spatial: 2,
    cap: 2,
    ramp: 3.0,
    min_blend: 0.15,
    min_alpha_scale: 2.0,
    trace_scale: 1.5,
    screen_hyst: 0.94,
    screen_weight: 5.0,
    hyst: [0.94, 0.90, 0.90],
    iters: 1,
    batch: 12,
    ls: STOCK_LS,
};
/// 1.x's high-end values.
const MAX: Tune = Tune {
    denoise: true,
    spatial: 1,
    cap: 1,
    ramp: 2.0,
    min_blend: 0.25,
    min_alpha_scale: 3.0,
    trace_scale: 3.0,
    screen_hyst: 0.86,
    screen_weight: 3.5,
    hyst: [0.90, 0.82, 0.85],
    iters: 3,
    batch: 24,
    ls: [0.88, 0.35, 0.82],
};
/// 2.0's raw bypass: the reflections' denoiser and spatial passes off, 1 sample to DLSS.
const RAW: Tune = Tune {
    denoise: false,
    spatial: 0,
    cap: 1,
    ramp: 1.5,
    min_blend: 0.30,
    min_alpha_scale: 4.0,
    trace_scale: 1.5,
    screen_hyst: 0.94,
    screen_weight: 5.0,
    hyst: [0.94, 0.90, 0.90],
    iters: 1,
    batch: 12,
    ls: STOCK_LS,
};

const NAMES: [&str; 5] = ["off", "crisp", "max", "raw", "auto"];

/// `LARP_RT_ULTRA`: 0 off, 1 crisp, 2 max, 3 raw (or rr), 4 auto.
fn mode() -> u32 {
    static MODE: OnceLock<u32> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LARP_RT_ULTRA").as_deref().map(str::trim) {
        Ok("crisp") => 1,
        Ok("max") => 2,
        Ok("raw" | "rr") => 3,
        Ok("auto") => 4,
        Ok("" | "off" | "0") | Err(_) => 0,
        Ok(other) => {
            tracing::warn!("LARP_RT_ULTRA={other}: none of off, crisp, raw, max, auto; off");
            0
        }
    })
}

/// `LARP_RT_Q3_PROBES`: the ultra tier's screen probe spacing, multiplier and scale.
fn q3_probes() -> (i32, i32, f32) {
    static P: OnceLock<(i32, i32, f32)> = OnceLock::new();
    *P.get_or_init(|| match std::env::var("LARP_RT_Q3_PROBES").as_deref().map(str::trim) {
        Ok("16") => (16, 2, 2.0),
        Ok("8") => (8, 1, 4.0),
        Ok("" | "32") | Err(_) => (32, 4, 2.0),
        Ok(other) => {
            tracing::warn!("LARP_RT_Q3_PROBES={other}: none of 32, 16, 8; 32");
            (32, 4, 2.0)
        }
    })
}

/// `LARP_RT_EXPERIMENTAL`: `1` on, `0` off; unset, on with a tuning preset (as before the split).
fn experimental_asked() -> bool {
    match std::env::var("LARP_RT_EXPERIMENTAL").as_deref().map(str::trim) {
        Ok("1" | "on") => true,
        Ok("0" | "off") => false,
        _ => mode() != 0,
    }
}

/// Experimental ray tracing is on: Q2+ was written (the build's values checked).
static EXPERIMENTAL: AtomicBool = AtomicBool::new(false);
/// Full-res Q3 may run: experimental on, the ultra tier's row and switches held their stock values
/// and the reset and teardown are hooked.
static Q3_READY: AtomicBool = AtomicBool::new(false);
/// The upscale switch held its stock value: it may be kept in step with the tier.
static UPSCALE_OK: AtomicBool = AtomicBool::new(false);

/// Whether experimental ray tracing (Q2+) runs.
pub fn experimental() -> bool {
    EXPERIMENTAL.load(Relaxed)
}

/// Whether global illumination Ultra runs as 2.0's full-res Q3 (else `crate::settings` holds it at High).
pub fn q3_ready() -> bool {
    Q3_READY.load(Relaxed)
}

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The live tuning may run: a preset is on and every place held its stock value.
static TUNING: AtomicBool = AtomicBool::new(false);
/// The preset last written (for the log): 0 none.
static WROTE: AtomicU32 = AtomicU32::new(0);
static LIVE_FIXES: AtomicU32 = AtomicU32::new(0);
static DOUBLE_FREES: AtomicU32 = AtomicU32::new(0);

fn at<T: Copy>(base: usize, rva: usize) -> *mut T {
    (base + rva) as *mut T
}

/// # Safety
/// `base` is the title's image, `rva` a place of `T` in its writable data.
unsafe fn read<T: Copy>(base: usize, rva: usize) -> T {
    unsafe { at::<T>(base, rva).read_volatile() }
}

/// # Safety
/// As [`read`].
unsafe fn write<T: Copy + PartialEq>(base: usize, rva: usize, v: T) {
    unsafe {
        if at::<T>(base, rva).read_volatile() != v {
            at::<T>(base, rva).write_volatile(v);
        }
    }
}

/// `1 / (e1 - e0)` would be infinite (the ultra tier's `[1, 1, ...]`).
fn degenerate(v: [f32; 4]) -> bool {
    (v[1] - v[0]).abs() < 1e-4 && v[0] > 0.5
}

/// The retail build's stock values of the tuned globals, read before the title runs: where one
/// differs, the build is not the one this map is of (or another tool changed it).
///
/// # Safety
/// `base` is the title's image of the retail build.
unsafe fn stock_mismatches(base: usize) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let f = |rva| unsafe { read::<f32>(base, rva) };
    let i = |rva| unsafe { read::<i32>(base, rva) };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    if i(Q2 + 0x40) != 24 { bad.push("Q2 SSR steps") }
    if i(Q2 + 0xF0) != 16 { bad.push("Q2 probe atlas") }
    if !near(f(Q2 + 0x70), 0.5) || !near(f(Q2 + 0x74), 0.75) { bad.push("Q2 roughness") }
    if !near(f(SR_RAMP), 8.0) { bad.push("SR ramp") }
    if !near(f(SR_MIN_BLEND), 0.05) { bad.push("SR min blend") }
    if !near(f(SR_MIN_ALPHA2), 0.025) || !near(f(SR_MIN_ALPHA2 + 4), 0.05) { bad.push("SR min alpha") }
    if !near(f(SR_TRACE4), 75.0) || !near(f(SR_TRACE4 + 4), 150.0) { bad.push("SR trace distance") }
    if !near(f(GI_SCREEN_HYST), 0.995) || !near(f(GI_SCREEN_WEIGHT), 8.0) { bad.push("screen probes") }
    if !near(f(GI_HYST1), 0.995) || !near(f(GI_HYST2), 0.95) || !near(f(GI_HYST3), 0.95) { bad.push("radiance cache") }
    if i(GI_ITERS) != 1 || i(GI_BATCH) != 8 { bad.push("radiance cache rate") }
    if !near(f(LS_BLEND), 1.0) || !near(f(LS_BASE1), 0.25) || !near(f(LS_BASE2), 0.75) { bad.push("local shadows") }
    bad
}

/// The ultra tier's row and the probes' clamp as the retail build has them (2.0's guide).
///
/// # Safety
/// As [`stock_mismatches`].
unsafe fn q3_mismatches(base: usize) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let i = |rva| unsafe { read::<i32>(base, rva) };
    if i(Q3_PROBE_SPACING) != 8 || i(Q3_PROBE_MULT) != 1 || (unsafe { read::<f32>(base, Q3_PROBE_SCALE) } - 4.0).abs() > 1e-4 {
        bad.push("Q3 screen probes")
    }
    if Q3_CAPS.iter().any(|&c| i(c) != 16) { bad.push("Q3 reflection passes") }
    if i(PROBE_CLAMP) != 32 { bad.push("probe spacing clamp") }
    bad
}

/// The ultra tier's degenerate vectors and their live copies made finite.
///
/// # Safety
/// `base` is the retail build's image (checked by the caller).
unsafe fn guard_q3(base: usize) -> u32 {
    let mut n = 0;
    unsafe {
        for (rvas, safe) in [(&Q3_ROUGH[..], SAFE_ROUGH), (&Q3_REMAP[..], SAFE_REMAP), (&LIVE_ROUGH[..], SAFE_ROUGH), (&LIVE_REMAP[..], SAFE_REMAP)] {
            for &rva in rvas {
                if degenerate(read(base, rva)) {
                    write(base, rva, safe);
                    n += 1;
                }
            }
        }
    }
    n
}

/// The upscale switch in step with the active tier: full-res direct at Q3, the 2x upscaler below.
///
/// # Safety
/// As [`guard_q3`].
unsafe fn sync_upscale(base: usize) {
    if UPSCALE_OK.load(Relaxed) {
        unsafe {
            let tier: i32 = read(base, GI_TIER);
            write(base, SR_UPSCALE, u8::from(tier != 3));
        }
    }
}

/// The ultra tier's row for full-res Q3: the probe spacing and the reflections' passes.
///
/// # Safety
/// As [`guard_q3`]; the row checked by [`q3_mismatches`].
unsafe fn write_q3_row(base: usize, reset_clamp: bool) {
    let (spacing, mult, scale) = q3_probes();
    let (cap, passes) = if tune_now().1.denoise { (2, 2) } else { (1, 0) };
    unsafe {
        write(base, Q3_PROBE_SPACING, spacing);
        write(base, Q3_PROBE_MULT, mult);
        write(base, Q3_PROBE_SCALE, scale);
        write(base, Q3_CAPS[0], cap);
        write(base, Q3_CAPS[1], cap);
        write(base, Q3_CAPS[2], passes);
        if reset_clamp {
            // The probes' init keeps min(clamp, spacing): set it again so a run at 8 does not stick.
            write(base, PROBE_CLAMP, spacing.max(8));
        }
    }
}

/// At the entry of the reflections reset (its callers pass nothing this reads): the guards and the
/// row in place before the reset copies them.
unsafe extern "C" fn on_sr_reset(_regs: *mut larp_loader::callhook::Regs) {
    let base = BASE.load(Relaxed);
    // SAFETY: the retail build (install checked it); the title's reset thread.
    unsafe {
        guard_q3(base);
        if Q3_READY.load(Relaxed) {
            write_q3_row(base, true);
        }
        sync_upscale(base);
    }
}

/// At the entry of the reflections' teardown: the aliased tile slots of the A arrays cleared, so the
/// B arrays' free is the only one.
unsafe extern "C" fn on_sr_destroy(_regs: *mut larp_loader::callhook::Regs) {
    let base = BASE.load(Relaxed);
    let mut cleared = 0;
    // SAFETY: the retail build's tile arrays, [u64; 3] each.
    unsafe {
        for (a, b) in [(TILE_BUF_A, TILE_BUF_B), (TILE_VIEW_A, TILE_VIEW_B)] {
            for k in 0..3 {
                let x: u64 = read(base, a + k * 8);
                if x != 0 && x == read::<u64>(base, b + k * 8) {
                    at::<u64>(base, a + k * 8).write_volatile(0);
                    cleared += 1;
                }
            }
        }
    }
    if cleared > 0 && DOUBLE_FREES.fetch_add(1, Relaxed) < 4 {
        tracing::info!(cleared, "RT Ultra: the reflections' teardown would have freed aliased tiles twice; cleared first");
    }
}

/// Before the title runs, on the retail build (`apps/larp` `hooks.rs`): the guards, the reset and
/// teardown hooks, and with experimental ray tracing or a preset the checks, Q2+ and full-res Q3.
pub fn install(base: usize) {
    BASE.store(base, Relaxed);
    // SAFETY: the retail build's table, writable data, before any title thread runs.
    let guarded = unsafe { guard_q3(base) };
    // SAFETY: as above.
    let upscale = unsafe { read::<u8>(base, SR_UPSCALE) };
    UPSCALE_OK.store(upscale == 1, Relaxed);
    if upscale != 1 {
        tracing::warn!(upscale, "RT Ultra: the reflections' upscale switch is not the retail build's 1; left alone");
    }
    // SAFETY: the title's mapped code, the entries compared by `hook_entry`; no title thread runs yet.
    let reset = unsafe { larp_loader::callhook::hook_entry(base + SR_RESET, &SR_RESET_ENTRY, on_sr_reset) };
    let destroy = unsafe { larp_loader::callhook::hook_entry(base + SR_DESTROY, &SR_DESTROY_ENTRY, on_sr_destroy) };
    if let Err(e) = &reset {
        tracing::warn!("RT Ultra: the reflections reset not hooked ({e}); the guards hold once a frame only");
    }
    if let Err(e) = &destroy {
        tracing::warn!("RT Ultra: the reflections' teardown not hooked ({e}); global illumination Ultra stays held at High");
    }
    let m = mode();
    let q2plus = experimental_asked();
    if m == 0 && !q2plus {
        tracing::info!(guarded, "ray tracing: the fixes only (the ultra tier's guards on); experimental ray tracing and the tuning presets off");
        return;
    }
    // SAFETY: as above.
    let bad = unsafe { stock_mismatches(base) };
    if !bad.is_empty() {
        tracing::warn!("RT Ultra: left off, these places do not hold the retail build's values: {}", bad.join(", "));
        return;
    }
    if q2plus {
        // SAFETY: as above: the high tier's row (its roughness range kept, 2.0's clean Q2+).
        unsafe {
            write(base, Q2 + 0x40, 32i32);
            write(base, Q2 + 0xF0, 32i32);
        }
        EXPERIMENTAL.store(true, Relaxed);
        // SAFETY: as above.
        let q3_bad = unsafe { q3_mismatches(base) };
        if !q3_bad.is_empty() {
            tracing::warn!("RT Ultra: full-res Q3 left off, these places do not hold the retail build's values: {}", q3_bad.join(", "));
        } else if reset.is_ok() && destroy.is_ok() && UPSCALE_OK.load(Relaxed) {
            // SAFETY: as above, the row checked.
            unsafe { write_q3_row(base, true) };
            Q3_READY.store(true, Relaxed);
        }
        let (spacing, ..) = q3_probes();
        tracing::info!(
            guarded,
            full_res_q3 = q3_ready(),
            q3_probes = spacing,
            "experimental ray tracing: on (LARP_RT_EXPERIMENTAL): the high tier takes 32 march steps and a 32 probe atlas; \
             global illumination Ultra runs as full-res Q3 (larp-rt-ultra 2.0) where its places checked, else as High+"
        );
    }
    if m != 0 {
        TUNING.store(true, Relaxed);
        tracing::info!(preset = NAMES[m as usize], "ray tracing: the tuning preset on (LARP_RT_ULTRA)");
    }
}

/// The preset this frame: `auto` follows Ray Reconstruction. With no preset, crisp's passes are
/// what the ultra tier's row takes (2.0's default).
fn tune_now() -> (u32, Tune) {
    match mode() {
        2 => (2, MAX),
        3 => (3, RAW),
        4 if larp_gpu::dlss::rr_active() => (3, RAW),
        _ => (1, CRISP),
    }
}

/// Once a frame (the settings manager's condition, or a thread where that is not hooked): the live
/// copies of the ultra tier's vectors kept finite, the upscale switch in step with the tier (the
/// timecycle writes it), and the preset's values written again where the title wrote its own.
pub fn frame() {
    let base = BASE.load(Relaxed);
    if base == 0 {
        return;
    }
    // SAFETY: the retail build's live copies (install checked the build).
    unsafe {
        let n = guard_q3(base);
        if n > 0 && LIVE_FIXES.fetch_add(1, Relaxed) < 4 {
            tracing::info!(n, "RT Ultra: an ultra tier reflection vector made finite (it would be NaN)");
        }
        sync_upscale(base);
    }
    if !TUNING.load(Relaxed) {
        return;
    }
    let (which, t) = tune_now();
    // SAFETY: the retail build's live globals, checked at install.
    unsafe {
        write(base, SR_DENOISE, u8::from(t.denoise));
        write(base, SR_SPATIAL, if t.denoise { t.spatial } else { 0 });
        write(base, SR_CAP1, t.cap);
        write(base, SR_CAP2, t.cap);
        write(base, SR_RAMP, t.ramp);
        write(base, SR_MIN_BLEND, t.min_blend);
        let alpha = STOCK_MIN_ALPHA2.map(|a| (a * t.min_alpha_scale).clamp(0.005, 0.5));
        write(base, SR_MIN_ALPHA2, alpha);
        write(base, SR_TRACE4, STOCK_TRACE4.map(|d| (d * t.trace_scale).clamp(50.0, 600.0)));
        write(base, GI_SCREEN_HYST, t.screen_hyst);
        write(base, GI_SCREEN_WEIGHT, t.screen_weight);
        write(base, GI_HYST1, t.hyst[0]);
        write(base, GI_HYST2, t.hyst[1]);
        write(base, GI_HYST3, t.hyst[2]);
        write(base, GI_ITERS, t.iters);
        write(base, GI_BATCH, t.batch);
        write(base, LS_BLEND, t.ls[0]);
        write(base, LS_BASE1, t.ls[1]);
        write(base, LS_BASE2, t.ls[2]);
    }
    if WROTE.swap(which, Relaxed) != which {
        tracing::info!(preset = ["", "crisp", "max", "raw (the reflections' denoisers off)"][which as usize], "RT Ultra: live values");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presets_keep_the_values_in_range() {
        for t in [CRISP, MAX, RAW] {
            assert!(t.ramp >= 1.0 && t.min_blend <= 0.5 && t.trace_scale <= 3.0);
            assert!(t.hyst.iter().all(|h| (0.5..1.0).contains(h)));
        }
        assert!(!RAW.denoise && RAW.spatial == 0);
    }

    #[test]
    fn the_safe_vectors_are_finite_and_the_stock_one_is_not() {
        assert!(degenerate([1.0; 4]));
        for v in [SAFE_ROUGH, SAFE_REMAP] {
            assert!(!degenerate(v));
            assert!((1.0 / (v[1] - v[0])).is_finite());
        }
    }

    #[test]
    fn writes_only_what_differs_and_reads_back() {
        let mut mem = vec![0u128; 4];
        let base = mem.as_mut_ptr() as usize;
        unsafe {
            write(base, 16, [1.0f32; 4]);
            assert_eq!(read::<[f32; 4]>(base, 16), [1.0; 4]);
            write(base, 16, SAFE_ROUGH);
            assert_eq!(read::<[f32; 4]>(base, 16), SAFE_ROUGH);
        }
    }
}
