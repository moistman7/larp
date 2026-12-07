//! UI state and loading viewport for the verified retail widescreen layout.

use std::sync::atomic::{AtomicU8, Ordering};

use larp_gpu::hud_layout::{self, HudState};
use larp_loader::callhook::{self, Regs};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::mapmouse::ptr_ok;

const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;
const EXTRA_PAUSE: usize = 0x0745_3ed0;
const LOADING_VIEWPORT_CALL: usize = 0x0404_21ab;
const SET_MOVIE_VIEWPORT: usize = 0x013c_ba40;
const MAP_MARKER_UPDATE: (usize, usize) = (0x0107_7596, 0x009e_eca0);
static LOADING_VIEWPORT: LoadingViewport = LoadingViewport(AtomicU8::new(LoadingViewport::UNSET));
const UI_MODAL_MGR: usize = 0x09e2_4df8;
const LOCAL_PLAYER: usize = 0x0ab5_6e38;
const UI_HUD_MGR: usize = 0x0999_abd8;
const HUD_STD_STATE_VFN: usize = 0x04df_8430;
const HUD_QUICK_SELECT: u32 = 0x2c79_0e9c;
const HUD_PAUSE_MENU: u32 = 0x01c4_6ad2;
const HUD_SHOP_MENU: u32 = 0x4ce0_2008;
const MAP_CURSOR_PIXELS: (usize, usize) = (0x0232_46fc, 0x0232_4770);
const MAP_MARKER_FOCUS: (usize, usize) = (0x0232_3009, 0x0232_4d50);
const MAP_CURSOR_RAYS: [(usize, usize); 4] = [
    (0x0232_4f38, 0x02a7_eb60),
    (0x0232_3a05, 0x0232_41d0),
    (0x0232_4198, 0x022d_a890),
    (0x0232_4757, 0x02a7_ebe0),
];
const MAP_ZOOM_CURSOR_READ: usize = 0x0232_4356;

fn read<const N: usize>(base: usize, offset: usize) -> Option<[u8; N]> {
    let at = base.checked_add(offset)?;
    let mut bytes = [0; N];
    // SAFETY: Windows checks the source mapping and copies at most N bytes.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            at as *const _,
            bytes.as_mut_ptr().cast(),
            N,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(bytes)
}

fn pointer(base: usize, offset: usize) -> Option<usize> {
    let address = usize::from_le_bytes(read(base, offset)?);
    ptr_ok(address as u64).then_some(address)
}

fn active_component(base: usize, hash: u32, transitions: bool) -> Option<bool> {
    let manager = pointer(base, UI_HUD_MGR)?;
    let entries = pointer(manager, 0x20)?;
    let count = usize::from(u16::from_le_bytes(read(manager, 0x28)?));
    if !(1..=4096).contains(&count) {
        return None;
    }
    let mut lo = 0;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let entry = entries.checked_add(mid * 16)?;
        match u32::from_le_bytes(read(entry, 0)?).cmp(&hash) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let component = pointer(entry, 8)?;
                let vtable = pointer(component, 0)?;
                if pointer(vtable, 0x28)? != base + HUD_STD_STATE_VFN {
                    return Some(false);
                }
                let [state] = read(component, 0x3a)?;
                if transitions {
                    return Some(matches!(state, 2 | 3));
                }
                let flags = u32::from_le_bytes(read(component, 0x34)?);
                return Some(
                    state == 2
                        && read(component, 0x38)? == [0, 0]
                        && (flags & 2 != 0 || flags & 1 == 0),
                );
            }
        }
    }
    Some(false)
}

fn title_hud_state() -> HudState {
    let Some(base) = crate::runtime::main_image() else {
        return HudState::OtherMenu;
    };
    if loading_ui_active(base) {
        return HudState::Loading;
    }
    if read(base, LOCAL_PLAYER) == Some([0; 8]) {
        return HudState::Startup;
    }
    if crate::mapmouse::is_map_active() {
        return HudState::Map;
    }
    if read(base, UI_FRONTEND_ACTIVE) != Some([0]) {
        return HudState::OtherMenu;
    }
    if active_component(base, HUD_PAUSE_MENU, true) == Some(true) {
        return HudState::Pause;
    }
    if active_component(base, HUD_SHOP_MENU, false) == Some(true) {
        return HudState::OtherMenu;
    }
    if active_component(base, HUD_QUICK_SELECT, false) == Some(true) {
        return HudState::Gameplay;
    }
    if read(base, EXTRA_PAUSE) != Some([0; 4])
        || pointer(base, UI_MODAL_MGR).is_some_and(|modal| read(modal, 0x14) != Some([0; 4]))
    {
        return HudState::OtherMenu;
    }
    if read(base, USER_PAUSE) == Some([0]) && read(base, MENU_PAUSE) == Some([0]) {
        HudState::Gameplay
    } else {
        HudState::Pause
    }
}

fn loading_ui_active(base: usize) -> bool {
    read(base, EXTRA_PAUSE)
        .map(u32::from_le_bytes)
        .is_some_and(|phase| LOADING_VIEWPORT.active(phase))
}

#[derive(Default)]
struct LoadingViewport(AtomicU8);

impl LoadingViewport {
    const UNSET: u8 = 0;
    const PLACED: u8 = 1;
    const PRESENTING: u8 = 2;

    fn placed(&self) {
        self.0.fetch_max(Self::PLACED, Ordering::Release);
    }

    fn active(&self, phase: u32) -> bool {
        let loading = matches!(phase, 2 | 3);
        // A movie can set its viewport before the first loading present.
        let previous = self
            .0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                match (loading, state) {
                    (true, Self::PLACED) => Some(Self::PRESENTING),
                    (false, Self::PRESENTING) => Some(Self::UNSET),
                    _ => None,
                }
            });
        loading && previous.unwrap_or_else(|state| state) != Self::UNSET
    }
}

fn loading_viewport(stage: (u32, u32), surface: [f32; 2], absolute: bool) -> Option<(f32, f32)> {
    let (width, height) = (stage.0 as f32, stage.1 as f32);
    let author_width = height * 16.0 / 9.0;
    if surface != [width, height] || width <= author_width {
        return None;
    }
    let units = if absolute { 1.0 } else { width };
    Some(((width - author_width) * 0.5 / units, author_width / units))
}

fn map_gutter((width, height): (u32, u32)) -> f32 {
    ((width as f32 - height as f32 * 16.0 / 9.0) * 0.5).max(0.0)
}

fn map_cursor_to_stage(cursor: [f32; 2], (width, height): (u32, u32)) -> [f32; 2] {
    [cursor[0] * width as f32, cursor[1] * height as f32]
}

unsafe extern "C" fn map_marker_focus_before(regs: *mut Regs) {
    let Some(stage) = hud_layout::active_virtual_size() else { return };
    // SAFETY: this call passes the live map input handler and its temporary cursor copy.
    unsafe {
        let regs = &*regs;
        if !ptr_ok(regs.rcx) || !ptr_ok(regs.r8) {
            return;
        }
        let handler = regs.rcx as *const u8;
        // The title saves normalized coordinates before applying the widget gutter.
        let cursor = handler.add(0xa8).cast::<[f32; 2]>().read_unaligned();
        (regs.r8 as *mut [f32; 2]).write_unaligned(map_cursor_to_stage(cursor, stage));
    }
}

fn map_marker_viewport(
    stage: (u32, u32),
    surface: [f32; 2],
    viewport: [f32; 4],
) -> Option<(f32, f32)> {
    let [width, height] = [stage.0 as f32, stage.1 as f32];
    let [left, top, size, view_height] = viewport;
    let gutter = map_gutter(stage);
    (surface == [width, height]
        && gutter > 0.0
        && top == 0.0
        && view_height == height
        && (left - gutter).abs() <= 1.0
        && (size - (width - 2.0 * gutter)).abs() <= 1.0)
        .then_some((0.0, width))
}

unsafe extern "C" fn map_cursor_before(regs: *mut Regs) {
    if let Some(stage) = hud_layout::active_virtual_size() {
        hud_layout::note_map_cursor();
        // SAFETY: r8 points to the checked call's writable normalized cursor.
        unsafe {
            let cursor = (*regs).r8;
            if ptr_ok(cursor) {
                *(cursor as *mut f32) -= map_gutter(stage) / stage.0 as f32;
            }
        }
    }
}

unsafe extern "C" fn map_ray_before(regs: *mut Regs) {
    if let Some(stage) = hud_layout::active_virtual_size() {
        // SAFETY: rdx points to these checked calls' writable pixel coordinates.
        unsafe {
            let pixels = (*regs).rdx;
            if ptr_ok(pixels) {
                *(pixels as *mut f32) += map_gutter(stage);
            }
        }
    }
}

unsafe extern "C" fn loading_viewport_before(regs: *mut Regs) {
    let Some(stage) = hud_layout::active_virtual_size() else { return };
    // SAFETY: this checked call site passes a live movie in rcx.
    unsafe {
        if !ptr_ok((*regs).rcx) {
            return;
        }
        let movie = (*regs).rcx as *mut u8;
        let absolute = *movie.add(0xcc) & 4 != 0;
        let surface = movie.add(0xa0).cast::<[f32; 2]>().read_unaligned();
        if let Some((left, width)) = loading_viewport(stage, surface, absolute) {
            movie.add(0x90).cast::<f32>().write_unaligned(left);
            movie.add(0xa8).cast::<f32>().write_unaligned(width);
            LOADING_VIEWPORT.placed();
        }
    }
}

unsafe extern "C" fn map_marker_update_before(regs: *mut Regs) {
    let Some(stage) = hud_layout::active_virtual_size() else { return };
    // SAFETY: the checked update call holds the map movie wrapper's lock.
    unsafe {
        if !ptr_ok((*regs).rcx) {
            return;
        }
        let wrapper = (*regs).rcx as *mut u8;
        let movie = wrapper.add(0x38).cast::<*mut u8>().read_unaligned();
        if !ptr_ok(movie as u64) || *movie.add(0xcc) & 0x84 != 0x84 {
            return;
        }
        let [left, top] = movie.add(0x90).cast::<[f32; 2]>().read_unaligned();
        let [width, height] = movie.add(0xa8).cast::<[f32; 2]>().read_unaligned();
        let surface = movie.add(0xa0).cast::<[f32; 2]>().read_unaligned();
        if let Some((left, width)) = map_marker_viewport(stage, surface, [left, top, width, height]) {
            movie.add(0x90).cast::<f32>().write_unaligned(left);
            movie.add(0xa8).cast::<f32>().write_unaligned(width);
            // The movie update consumes the pending viewport flag.
            *movie.add(0xcc) |= 0x40;
        }
    }
}

/// # Safety
/// The verified retail Series X image must be mapped and its threads stopped.
pub unsafe fn install(base: usize) -> Result<(), String> {
    let hooks = [
        (LOADING_VIEWPORT_CALL, SET_MOVIE_VIEWPORT, loading_viewport_before as callhook::Before),
        (MAP_MARKER_UPDATE.0, MAP_MARKER_UPDATE.1, map_marker_update_before as callhook::Before),
        (MAP_MARKER_FOCUS.0, MAP_MARKER_FOCUS.1, map_marker_focus_before as callhook::Before),
        (MAP_CURSOR_PIXELS.0, MAP_CURSOR_PIXELS.1, map_cursor_before as callhook::Before),
    ].into_iter().chain(MAP_CURSOR_RAYS.map(|(site, target)| (site, target, map_ray_before as callhook::Before)));
    // SAFETY: the executable was verified and no title thread runs yet.
    unsafe {
        for (site, target, before) in hooks {
            callhook::redirect_call(base + site, base + target, before).map_err(|error| error.to_string())?;
        }
        // Zoom reads the saved cursor before its widget-only gutter adjustment.
        larp_loader::patch(
            base + MAP_ZOOM_CURSOR_READ,
            &[0xc5, 0xfb, 0x10, 0x87, 0x40, 0x01, 0, 0, 0xc5, 0xfb, 0x10, 0x0b, 0xc5, 0xf8, 0x5e, 0xc1],
            &[0xc5, 0xfb, 0x10, 0x87, 0xa8, 0, 0, 0, 0x0f, 0x1f, 0x84, 0, 0, 0, 0, 0],
        ).map_err(|error| error.to_string())?;
    }
    hud_layout::set_state_probe(title_hud_state);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_hud_map_focus_uses_stage_pixels_across_the_full_width() {
        assert_eq!(map_cursor_to_stage([0.125, 0.5], (7680, 2160)), [960.0, 1080.0]);
        assert_eq!(map_cursor_to_stage([0.5, 0.5], (7680, 2160)), [3840.0, 1080.0]);
        assert_eq!(map_cursor_to_stage([0.875, 0.5], (7680, 2160)), [6720.0, 1080.0]);
        assert_eq!(map_cursor_to_stage([0.0, 1.0], (6880, 2880)), [0.0, 2880.0]);
    }

    #[test]
    fn pause_map_markers_use_the_full_wide_stage() {
        let wide = (7680, 2160);
        assert_eq!(
            map_marker_viewport(wide, [7680.0, 2160.0], [1920.0, 0.0, 3840.0, 2160.0]),
            Some((0.0, 7680.0)),
        );
        assert_eq!(
            map_marker_viewport((6880, 2880), [6880.0, 2880.0], [880.0, 0.0, 5120.0, 2880.0]),
            Some((0.0, 6880.0)),
        );
        assert_eq!(
            map_marker_viewport(wide, [7680.0, 2160.0], [0.0, 0.0, 7680.0, 2160.0]),
            None,
        );
        assert_eq!(
            map_marker_viewport(wide, [994.0, 624.0], [0.0, 0.0, 994.0, 624.0]),
            None,
        );
        assert_eq!(
            map_marker_viewport((3840, 2160), [3840.0, 2160.0], [0.0, 0.0, 3840.0, 2160.0]),
            None,
        );
    }

    #[test]
    fn map_cursor_gutter_tracks_the_active_hud_scale() {
        assert_eq!(map_gutter((3840, 2160)), 0.0);
        assert_eq!(map_gutter((5160, 2160)), 660.0);
        assert_eq!(map_gutter((6880, 2880)), 880.0);
        assert_eq!(map_gutter((7680, 2160)), 1920.0);
    }

    #[test]
    fn loading_viewport_fits_the_current_stage_at_each_hud_scale() {
        assert_eq!(loading_viewport((7680, 2160), [7680.0, 2160.0], false), Some((0.25, 0.5)));
        assert_eq!(loading_viewport((6880, 2880), [6880.0, 2880.0], true), Some((880.0, 5120.0)));
        assert_eq!(loading_viewport((7680, 2160), [3840.0, 2160.0], true), None);
    }

    #[test]
    fn loading_state_clears_after_the_movie_phase() {
        let viewport = LoadingViewport::default();
        assert!(!viewport.active(2));
        viewport.placed();
        assert!(viewport.active(2));
        assert!(viewport.active(3));
        assert!(!viewport.active(0));
        assert!(!viewport.active(2));
    }
}
