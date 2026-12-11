//! Direct 1:1 mouse camera (`LARP_MOUSE_CAMERA=direct`, default on when MnK is
//! active), for build 1.0.2.1 (RVAs from the preferred base `0x140000000`). Set
//! `LARP_MOUSE_CAMERA=stick` (or `0`/`off`) to restore emulated right-stick
//! camera control (`gameinput::mouse`).
//!
//! Ported from Darner (`crates/darner-hle/src/mousehook.rs`, GPL-3.0,
//! TrustNo1, git.gtahub.st/trustno1/Darner): the look hook and the radial
//! wheel check.
//!
//! Hooks `look_pull` (`0x140e4e3d0`), the one consumer that fills the
//! `LookInputBlock` `(dHeading, dPitch)` radian deltas for both of the
//! title's look cameras. When it returns, the raw mouse motion since the last
//! call, times the sensitivity and the title's own zoom scale (`[block +
//! 0x30]`, `[block + 0x34]`), is added to the deltas `[block + 0x00]`
//! (heading) and `[block + 0x04]` (pitch): no stick, no dead zone, no
//! smoothing, no acceleration. While the weapon / radio wheel is open, or
//! the title has not asked for the camera lately (menus, the map), the mouse
//! goes to the right stick as before. Nothing is hooked unless the hook's
//! prologue matches that build's bytes.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use larp_loader::callhook::{self, Regs};

use crate::modules::gameinput::mouse;

const PREFERRED: usize = 0x1_4000_0000;
const LOOK_PULL: usize = 0x00e4_e3d0;
const LOOK_PULL_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53];

const ENGINE_TIME_MS: usize = 0x0abb_ef40;
const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;
const SYS_PAUSE: usize = 0x0744_6278;
const LOCAL_PLAYER: usize = 0x0ab5_6e38;
const UI_HUD_MGR: usize = 0x0999_abd8;
const HUD_STD_STATE_VFN: usize = 0x04df_8430;

/// The weapon / equipment / radio wheel.
const HUD_QUICK_SELECT: u32 = crate::namehash::joaat("hud_quick_select");
const HUD_PAUSE_MENU: u32 = crate::namehash::joaat("pause_menu");
const HUD_SHOP_MENU: u32 = crate::namehash::joaat("shop_menu");

/// Radians per mouse count at `sensitivity = 1.0` (Darner's default).
const DEFAULT_CAMERA_SENS: f32 = 0.0015;
/// The camera counts as live while the title asked for it this recently.
const LIVE_US: u64 = 100_000;
/// A second look camera that asks within this time gets the same motion.
const BLEND_US: u64 = 1_500;
/// Maximum age of the cached radial-wheel hint before falling back to a live HUD check.
const RADIAL_HINT_MAX_AGE_US: u64 = 50_000;

/// The image, once the look hook is in (0: not hooked).
static BASE: AtomicUsize = AtomicUsize::new(0);
static AFTER: AtomicUsize = AtomicUsize::new(0);
/// Cached radial-wheel flag refreshed on the 8 ms poll so `look_returned` avoids
/// walking the HUD table on the camera thread.
static RADIAL_WHEEL_CACHED: AtomicBool = AtomicBool::new(false);
static RADIAL_WHEEL_CACHED_US: AtomicU64 = AtomicU64::new(0);
/// Mouse counts not yet given to the camera.
static CAM_DX: AtomicI32 = AtomicI32::new(0);
static CAM_DY: AtomicI32 = AtomicI32::new(0);
/// When the title last asked for the camera (µs since [`START`]; 0: never).
static LAST_LOOK_US: AtomicU64 = AtomicU64::new(0);
/// `(block, when, dx, dy)` of the last hand-out, for the second camera.
static BLEND_LATCH: Mutex<(usize, u64, i32, i32)> = Mutex::new((0, 0, 0, 0));
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

fn parse_direct_camera(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        None => true,
        Some(v) if v.is_empty() => true,
        Some(v) => !matches!(v.as_str(), "0" | "off" | "false" | "no" | "stick" | "emulated"),
    }
}

/// Direct 1:1 mouse camera is on by default when mouse and keyboard are active,
/// unless opted out via `LARP_MOUSE_CAMERA=stick|0|off|false|emulated`.
static WANTED: LazyLock<bool> = LazyLock::new(|| {
    mouse::mnk_enabled() && parse_direct_camera(std::env::var("LARP_MOUSE_CAMERA").ok().as_deref())
});
/// Radians per count at `sensitivity = 1.0` (`LARP_MOUSE_CAMERA_SENS`).
static CAMERA_SENS: LazyLock<f32> = LazyLock::new(|| {
    std::env::var("LARP_MOUSE_CAMERA_SENS")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && (0.00005..=0.05).contains(v))
        .unwrap_or(DEFAULT_CAMERA_SENS)
});

thread_local! {
    /// Calls of `look_pull` under way on this thread: `(real_ret, block)`.
    static LOOK_CALLS: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
}

fn now_us() -> u64 {
    START.elapsed().as_micros() as u64 + 1
}

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

/// The mapped image's size, from its headers.
fn image_size(base: usize) -> usize {
    // SAFETY: a mapped image keeps its headers: `e_lfanew` at 0x3c, and the
    // 64-bit optional header's `SizeOfImage` at NT headers + 0x50.
    unsafe {
        let nt = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
        ((nt + 0x50) as *const u32).read_unaligned() as usize
    }
}

fn bytes(base: usize, rva: usize, n: usize) -> Vec<u8> {
    if rva.saturating_add(n) > image_size(base) {
        return Vec::new();
    }
    // SAFETY: inside the mapped image, whose headers gave its size.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, n) }.to_vec()
}

/// Whether the direct 1:1 mouse camera hook is installed (`LARP_MOUSE_CAMERA=direct`).
pub fn active() -> bool {
    BASE.load(Ordering::Acquire) != 0
}

/// Refreshes the cached radial-wheel state from the 8 ms input poll thread.
pub fn refresh_radial_wheel_cache() -> bool {
    let open = is_radial_wheel_active();
    RADIAL_WHEEL_CACHED.store(open, Ordering::Relaxed);
    RADIAL_WHEEL_CACHED_US.store(now_us(), Ordering::Release);
    open
}

fn cached_radial_wheel_active() -> bool {
    let last = RADIAL_WHEEL_CACHED_US.load(Ordering::Acquire);
    if last != 0 && now_us().saturating_sub(last) <= RADIAL_HINT_MAX_AGE_US {
        RADIAL_WHEEL_CACHED.load(Ordering::Relaxed)
    } else {
        is_radial_wheel_active()
    }
}

/// Raw mouse motion (counts), from `WM_INPUT` while the mouse is captured.
pub fn add_motion(dx: i32, dy: i32) {
    if BASE.load(Ordering::Relaxed) != 0 {
        CAM_DX.fetch_add(dx, Ordering::Relaxed);
        CAM_DY.fetch_add(dy, Ordering::Relaxed);
    }
}

/// Drops motion not yet given to the camera (the mouse was let go).
pub fn clear_motion() {
    CAM_DX.store(0, Ordering::Relaxed);
    CAM_DY.store(0, Ordering::Relaxed);
}

/// Whether the mouse turns the camera directly now: the hook is in, the
/// title asked for the camera lately, and no weapon / radio wheel is open.
/// Otherwise the mouse goes to the right stick.
pub fn camera_live() -> bool {
    if BASE.load(Ordering::Relaxed) == 0 || mouse::right_stick_mouse_active() {
        return false;
    }
    let last = LAST_LOOK_US.load(Ordering::Relaxed);
    last != 0 && now_us().saturating_sub(last) < LIVE_US && !cached_radial_wheel_active()
}

/// The motion since the last hand-out; repeated for the second camera that
/// asks within [`BLEND_US`]. Motion gathered while the camera was not asked
/// for (menus, the map) is dropped, so the view does not jump afterwards.
fn take_motion(block: usize) -> (i32, i32) {
    let now = now_us();
    let last = LAST_LOOK_US.swap(now, Ordering::Relaxed);
    let mut latch = BLEND_LATCH.lock().unwrap_or_else(|e| e.into_inner());
    let (last_block, last_us, last_dx, last_dy) = *latch;
    if block != last_block && last_block != 0 && now.saturating_sub(last_us) < BLEND_US {
        return (last_dx, last_dy);
    }
    let dx = CAM_DX.swap(0, Ordering::AcqRel);
    let dy = CAM_DY.swap(0, Ordering::AcqRel);
    let (dx, dy) = if last == 0 || now.saturating_sub(last) >= LIVE_US { (0, 0) } else { (dx, dy) };
    *latch = (block, now, dx, dy);
    (dx, dy)
}

unsafe extern "C" fn look_entered(regs: *mut Regs) {
    // SAFETY: `callhook`'s saved volatile registers and stack return slot.
    let regs = unsafe { &mut *regs };
    let block = regs.rcx;
    if !ptr_ok(block) {
        return;
    }
    LOOK_CALLS.with(|c| c.borrow_mut().push((regs.ret, block)));
    regs.ret = AFTER.load(Ordering::Relaxed) as u64;
}

unsafe extern "C" fn look_returned(_rax: u64, slot: *mut u64) {
    let Some((ret, block)) = LOOK_CALLS.with(|c| c.borrow_mut().pop()) else {
        crate::hook_return_lost("the mouse look hook (mousehook)");
    };
    // SAFETY: `after_code`'s return-address slot on the stack.
    unsafe { *slot = ret };

    if !mouse::mouse_captured() {
        clear_motion();
        LAST_LOOK_US.store(now_us(), Ordering::Relaxed);
        return;
    }
    if cached_radial_wheel_active() || mouse::right_stick_mouse_active() {
        clear_motion();
        // Keep `LAST_LOOK_US` fresh while the title is actively calling `look_pull`
        // so releasing Alt / drag / radial wheel hands back directly to `camera_live()`
        // without a 1-poll fallback into `smooth_mouse_stick`.
        LAST_LOOK_US.store(now_us(), Ordering::Relaxed);
        return;
    }
    let (dx, dy) = take_motion(block as usize);
    if dx == 0 && dy == 0 {
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        let base = BASE.load(Ordering::Relaxed);
        let sens = *CAMERA_SENS * mouse::camera_look_sensitivity();
        let invert_y = mouse::look_invert_y();
        // SAFETY: `block` is the live `LookInputBlock` whose callee just
        // filled `+0x00..+0x38`; `base + ENGINE_TIME_MS` lies inside mapped `.data`.
        unsafe {
            let zoom_x = (block as *const u8).add(0x30).cast::<f32>().read_unaligned();
            let zoom_y = (block as *const u8).add(0x34).cast::<f32>().read_unaligned();
            let sx = if zoom_x.is_finite() && (0.02..=2.0).contains(&zoom_x) { zoom_x } else { 1.0 };
            let sy = if zoom_y.is_finite() && (0.02..=2.0).contains(&zoom_y) { zoom_y } else { 1.0 };
            // Z up, right handed: the mouse right (+dx) turns clockwise
            // (-heading), the mouse up (-dy) raises the pitch.
            let dh = -(dx as f32) * sens * sx;
            let dp = if invert_y { dy as f32 } else { -(dy as f32) } * sens * sy;
            let heading_ptr = (block as *mut u8).cast::<f32>();
            let pitch_ptr = (block as *mut u8).add(0x04).cast::<f32>();
            let cur_h = heading_ptr.read_unaligned();
            let cur_p = pitch_ptr.read_unaligned();
            heading_ptr.write_unaligned(if cur_h.is_finite() { cur_h + dh } else { dh });
            pitch_ptr.write_unaligned(if cur_p.is_finite() { cur_p + dp } else { dp });
            // The block's "looked lately" fields, as a stick that moved.
            let now_ms = ((base + ENGINE_TIME_MS) as *const u32).read_unaligned();
            (block as *mut u8).add(0x8c).cast::<f32>().write_unaligned(1.0);
            (block as *mut u8).add(0x90).cast::<u32>().write_unaligned(now_ms);
            (block as *mut u8).add(0x94).write(1);
        }
    });
}

/// Whether the HUD component `hash` is shown, from the HUD manager's sorted
/// table (`count` entries at `entries`).
unsafe fn hud_comp_visible(
    base: usize, entries: u64, count: usize, hash: u32, visible_gate: u16,
) -> bool {
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let entry = entries + (mid * 16) as u64;
        // SAFETY: the caller checked `entries` points at a table of `count` entries.
        let entry_hash = unsafe { (entry as *const u32).read_unaligned() };
        match entry_hash.cmp(&hash) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                // SAFETY: each pointer is checked before it is read through.
                unsafe {
                    let comp = ((entry + 8) as *const u64).read_unaligned();
                    if !ptr_ok(comp) {
                        return false;
                    }
                    let vtbl = (comp as *const u64).read_unaligned();
                    if !ptr_ok(vtbl)
                        || ((vtbl + 0x28) as *const u64).read_unaligned()
                            != (base + HUD_STD_STATE_VFN) as u64
                    {
                        return false;
                    }
                    let gate = ((comp + 0x38) as *const u16).read_unaligned();
                    if ((comp + 0x3a) as *const u8).read() != 2
                        || gate != visible_gate
                    {
                        return false;
                    }
                    let vis = ((comp + 0x34) as *const u32).read_unaligned();
                    return (vis & 2) != 0 || (vis & 1) == 0;
                }
            }
        }
    }
    false
}

/// The HUD table, when it is there: `(entries, count)`.
unsafe fn hud_table(base: usize) -> Option<(u64, usize)> {
    // SAFETY: `base + UI_HUD_MGR` lies in the known build's `.data`; the
    // manager is checked before it is read through.
    unsafe {
        let mgr = ((base + UI_HUD_MGR) as *const u64).read_unaligned();
        if !ptr_ok(mgr) {
            return None;
        }
        let entries = ((mgr + 0x20) as *const u64).read_unaligned();
        let count = ((mgr + 0x28) as *const u16).read_unaligned() as usize;
        ((1..=4096).contains(&count) && ptr_ok(entries)).then_some((entries, count))
    }
}

static MAP_POI_CLOCK: std::sync::OnceLock<&'static AtomicU32> = std::sync::OnceLock::new();
static CONTROLLER_PREVIEW_STEP: std::sync::OnceLock<&'static AtomicU32> = std::sync::OnceLock::new();

static MENU_UI_DELTA_SCALE: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

pub unsafe fn install_menu_pacing(base: usize) {
    let last_menu_frame = Mutex::new(None::<std::time::Duration>);
    larp_gpu::frame::install_menu_probe(move || {
        let (pause_menu, submenu) = unsafe {
            let system_paused = ((base + SYS_PAUSE) as *const u8).read_volatile() != 0;
            hud_table(base).map_or((false, false), |(entries, count)| {
                let menu = hud_comp_visible(base, entries, count, HUD_PAUSE_MENU, 0);
                let submenu = !menu
                    && system_paused
                    && hud_comp_visible(base, entries, count, HUD_PAUSE_MENU, 1);
                (menu, submenu)
            })
        };
        let map = crate::mapmouse::is_map_active();
        let menu_time = START.elapsed();
        if let Some(clock) = MAP_POI_CLOCK.get() {
            let elapsed_ms = menu_time.as_millis() as u32;
            clock.store(elapsed_ms.wrapping_add(1).max(1), Ordering::Relaxed);
        }
        let menu = pause_menu || submenu || map;
        let mut last_frame = last_menu_frame.lock().unwrap_or_else(|err| err.into_inner());
        let previous = if menu { last_frame.replace(menu_time) } else { last_frame.take(); None };
        let scale = previous.map_or(1.0, |last| (menu_time.saturating_sub(last).as_secs_f32() * 30.0).min(1.0));
        if let Some(step) = CONTROLLER_PREVIEW_STEP.get() {
            let elapsed_ms = previous.map_or(0, |last| menu_time.as_millis().saturating_sub(last.as_millis())) as u32;
            step.store(elapsed_ms, Ordering::Relaxed);
        }
        MENU_UI_DELTA_SCALE.store(scale.to_bits(), Ordering::Release);
        !submenu && (pause_menu || map)
    });
}

const MOVIE_ADVANCE_SITE: usize = 0x0059_0cfc;
const MOVIE_ADVANCE_SLOT: usize = 0xb0;
const MAP_STICK_PAN_SITE: usize = 0x022d_b1c0;
const MAP_ADD_TARGET_DELTA: usize = 0x022d_aac0;
const MAP_TRIGGER_ZOOM_SITE: usize = 0x0232_3d47;
const MAP_TRIGGER_ZOOM: usize = 0x022d_af90;
static MAP_TRIGGER_ZOOM_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
const MAP_PULSE_PHASE_SITE: usize = 0x0092_c3a1;
const MAP_PULSE_PHASE: usize = 0x0092_c3f0;
static MAP_PULSE_PHASE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);


extern "system" fn advance_menu_movie(movie: usize, delta: f32, catch_up: u32, capture: u8) -> f32 {
    let advance: extern "system" fn(usize, f32, u32, u8) -> f32 = unsafe {
        let vtable = (movie as *const usize).read();
        std::mem::transmute(((vtable + MOVIE_ADVANCE_SLOT) as *const usize).read())
    };
    let scale = f32::from_bits(MENU_UI_DELTA_SCALE.load(Ordering::Acquire));
    advance(movie, delta * scale, catch_up, capture)
}

unsafe extern "C" fn scale_map_stick_pan(regs: *mut Regs) {
    let scale = f32::from_bits(MENU_UI_DELTA_SCALE.load(Ordering::Acquire));
    let delta = unsafe { (*regs).rdx as *mut [f32; 4] };
    unsafe {
        let [x, y, z, w] = delta.read();
        delta.write([x * scale, y * scale, z * scale, w]);
    }
}

extern "system" fn scale_map_trigger_zoom(camera: usize, delta: f32, pivot: *const [f32; 4]) -> u8 {
    let original: extern "system" fn(usize, f32, *const [f32; 4]) -> u8 =
        unsafe { std::mem::transmute(MAP_TRIGGER_ZOOM_ORIGINAL.load(Ordering::Acquire)) };
    let scale = f32::from_bits(MENU_UI_DELTA_SCALE.load(Ordering::Acquire));
    original(camera, delta * scale, pivot)
}

extern "system" fn map_pulse_phase(game_ms: u32, period_ms: u32) -> f32 {
    let original: extern "system" fn(u32, u32) -> f32 =
        unsafe { std::mem::transmute(MAP_PULSE_PHASE_ORIGINAL.load(Ordering::Acquire)) };
    let time_ms = if crate::mapmouse::is_map_active() {
        START.elapsed().as_millis() as u32
    } else {
        game_ms
    };
    original(time_ms, period_ms)
}

const POSTFX_ELAPSED: usize = 0x005d_d340;
const PAUSE_BACKGROUND_EFFECT: u32 = 0xf408_9660;
static POSTFX_ELAPSED_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

struct PauseBackgroundClock {
    instance: usize,
    started_at: u32,
    initial_elapsed: u32,
    anchor: Instant,
}

static PAUSE_BACKGROUND_CLOCK: Mutex<Option<PauseBackgroundClock>> = Mutex::new(None);

extern "system" fn postfx_elapsed(instance: usize) -> u32 {
    let original: extern "system" fn(usize) -> u32 =
        unsafe { std::mem::transmute(POSTFX_ELAPSED_ORIGINAL.load(Ordering::Acquire)) };
    let elapsed = original(instance);

    let (definition_id, started_at) = unsafe {
        if ((instance + 0xe0) as *const u8).read() == 1 {
            return elapsed;
        }
        let record = (instance as *const *const *const u32).read();
        if record.is_null() || record.read().is_null() {
            return elapsed;
        }
        (record.read().read(), ((instance + 0x14) as *const u32).read_unaligned())
    };
    if definition_id != PAUSE_BACKGROUND_EFFECT {
        return elapsed;
    }

    let mut clock = PAUSE_BACKGROUND_CLOCK.lock().unwrap_or_else(|err| err.into_inner());
    if !clock.as_ref().is_some_and(|state| state.instance == instance && state.started_at == started_at) {
        *clock = Some(PauseBackgroundClock {
            instance,
            started_at,
            initial_elapsed: elapsed,
            anchor: Instant::now(),
        });
    }
    let clock = clock.as_ref().expect("pause background clock initialized");
    clock.initial_elapsed.wrapping_add(clock.anchor.elapsed().as_millis() as u32)
}

pub unsafe fn install_fixed_menu_update(base: usize) {
    MAP_TRIGGER_ZOOM_ORIGINAL.store(base + MAP_TRIGGER_ZOOM, Ordering::Release);
    MAP_PULSE_PHASE_ORIGINAL.store(base + MAP_PULSE_PHASE, Ordering::Release);
    let target = base + POSTFX_ELAPSED;
    let displaced = unsafe { (target as *const [u8; 6]).read_unaligned() };
    if let Err(error) = unsafe {
        larp_loader::detour(
            target,
            &displaced,
            &[],
            postfx_elapsed as *const () as usize,
            &POSTFX_ELAPSED_ORIGINAL,
        )
    } {
        tracing::warn!(%error, "pause background timing hook could not be installed");
    }

    match unsafe {
        callhook::redirect_dword_reads(&[base + 0x022d_a923, base + 0x022c_9b11], 1)
    } {
        Ok(clock) => {
            let _ = MAP_POI_CLOCK.set(clock);
        }
        Err(error) => tracing::warn!(%error, "map POI clock could not be installed"),
    }

    match unsafe {
        callhook::redirect_dword_reads(&[base + 0x0239_040c], 0)
    } {
        Ok(step) => {
            let _ = CONTROLLER_PREVIEW_STEP.set(step);
        }
        Err(error) => tracing::warn!(%error, "controller preview clock could not be installed"),
    }
    unsafe {
        if let Err(error) = callhook::replace_call(
            base + MOVIE_ADVANCE_SITE,
            6,
            advance_menu_movie as *const () as usize,
        ) {
            tracing::warn!(%error, "menu movie timing hook could not be installed");
        }
        if let Err(error) = callhook::redirect_call_unchecked(
            base + MAP_STICK_PAN_SITE,
            base + MAP_ADD_TARGET_DELTA,
            scale_map_stick_pan,
        ) {
            tracing::warn!(%error, "map stick timing hook could not be installed");
        }
        if let Err(error) = callhook::replace_call(
            base + MAP_PULSE_PHASE_SITE,
            5,
            map_pulse_phase as *const () as usize,
        ) {
            tracing::warn!(%error, "map player marker pulse timing hook could not be installed");
        }
        if let Err(error) = callhook::replace_call(
            base + MAP_TRIGGER_ZOOM_SITE,
            5,
            scale_map_trigger_zoom as *const () as usize,
        ) {
            tracing::warn!(%error, "map trigger zoom timing hook could not be installed");
        }
    }
}

/// Whether the title shows its weapon / equipment / radio wheel
/// (`hud_quick_select`), and no pause or shop menu.
pub fn is_radial_wheel_active() -> bool {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: `BASE` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        if *((base + UI_FRONTEND_ACTIVE) as *const u8) != 0
            || *((base + USER_PAUSE) as *const u8) != 0
            || *((base + MENU_PAUSE) as *const u8) != 0
            || *((base + SYS_PAUSE) as *const u8) != 0
            || ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0
        {
            return false;
        }
        if let Some((entries, count)) = hud_table(base) {
            if hud_comp_visible(base, entries, count, HUD_PAUSE_MENU, 0)
                || hud_comp_visible(base, entries, count, HUD_SHOP_MENU, 0)
            {
                return false;
            }
            return hud_comp_visible(base, entries, count, HUD_QUICK_SELECT, 0);
        }
    }
    false
}

/// Places the look hook when `LARP_MOUSE_CAMERA=direct` and the image is
/// build 1.0.2.1 (its hook's prologue matches).
///
/// # Safety
/// `base` is the mapped title image and no title thread runs yet.
pub unsafe fn install(base: usize) {
    if !*WANTED {
        return;
    }
    let found = bytes(base, LOOK_PULL, LOOK_PULL_PROLOGUE.len());
    if found != LOOK_PULL_PROLOGUE {
        tracing::warn!(
            ?found,
            "mouse camera: the title's look function differs (another build?): the mouse stays on the right stick"
        );
        return;
    }
    let stub = match callhook::after_stub(look_returned) {
        Ok(stub) => stub,
        Err(e) => {
            tracing::warn!(error = %e, "mouse camera: no direct camera (after_stub failed)");
            return;
        }
    };
    AFTER.store(stub, Ordering::Relaxed);
    BASE.store(base, Ordering::Release);
    // SAFETY: the caller's promise; `hook_entry` checks the 8-byte prologue again.
    match unsafe { callhook::hook_entry(base + LOOK_PULL, &LOOK_PULL_PROLOGUE, look_entered) } {
        Ok(()) => tracing::info!(
            at = format_args!("{:#x}", PREFERRED + LOOK_PULL),
            radians_per_count = *CAMERA_SENS,
            "mouse camera: direct 1:1 camera hook installed (LARP_MOUSE_CAMERA=direct)"
        ),
        Err(e) => {
            BASE.store(0, Ordering::Release);
            tracing::warn!(error = %e, "mouse camera: hook not placed; the mouse stays on the right stick");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_direct_camera;

    /// The HUD names hash to the values the title's HUD manager keys by.
    #[test]
    fn hud_names_hash_to_the_titles_keys() {
        assert_eq!(super::HUD_QUICK_SELECT, 0x2c79_0e9c);
        assert_eq!(super::HUD_PAUSE_MENU, 0x01c4_6ad2);
        assert_eq!(super::HUD_SHOP_MENU, 0x4ce0_2008);
    }

    #[test]
    fn direct_camera_defaults_on_with_stick_opt_out() {
        assert!(parse_direct_camera(None));
        assert!(parse_direct_camera(Some("")));
        assert!(parse_direct_camera(Some("direct")));
        assert!(parse_direct_camera(Some("1")));
        assert!(parse_direct_camera(Some("native")));
        assert!(!parse_direct_camera(Some("stick")));
        assert!(!parse_direct_camera(Some("emulated")));
        assert!(!parse_direct_camera(Some("0")));
        assert!(!parse_direct_camera(Some("off")));
        assert!(!parse_direct_camera(Some("false")));
        assert!(!parse_direct_camera(Some(" OFF ")));
    }

    #[test]
    fn camera_live_is_true_immediately_after_fresh_last_look() {
        let prev_base = super::BASE.swap(0x1000, std::sync::atomic::Ordering::SeqCst);
        let prev_last = super::LAST_LOOK_US.swap(super::now_us(), std::sync::atomic::Ordering::SeqCst);
        let prev_wheel = super::RADIAL_WHEEL_CACHED.swap(false, std::sync::atomic::Ordering::SeqCst);
        let prev_wheel_us = super::RADIAL_WHEEL_CACHED_US.swap(super::now_us(), std::sync::atomic::Ordering::SeqCst);
        let live = super::camera_live();
        super::BASE.store(prev_base, std::sync::atomic::Ordering::SeqCst);
        super::LAST_LOOK_US.store(prev_last, std::sync::atomic::Ordering::SeqCst);
        super::RADIAL_WHEEL_CACHED.store(prev_wheel, std::sync::atomic::Ordering::SeqCst);
        super::RADIAL_WHEEL_CACHED_US.store(prev_wheel_us, std::sync::atomic::Ordering::SeqCst);
        assert!(live);
    }
}
