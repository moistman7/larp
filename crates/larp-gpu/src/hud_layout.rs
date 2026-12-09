//! The virtual HUD's stage and per-present UI state, and the experimental
//! minimap placement and scale, applied before HUD composition.
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;

static EDGES: AtomicBool = AtomicBool::new(false);
static SCALE: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static LIVE: AtomicBool = AtomicBool::new(false);
static ACTIVE_STAGE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum HudState {
    #[default]
    OtherMenu,
    Gameplay,
    Pause,
    Startup,
    Loading,
    Video,
    Map,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Frame {
    pub state: HudState,
    pub canvas: Option<(u32, u32)>,
    pub centered: bool,
}

static PROBE: OnceLock<fn() -> HudState> = OnceLock::new();
static FRAME: AtomicU8 = AtomicU8::new(HudState::OtherMenu as u8);
static MOVIE_UNTIL: AtomicU64 = AtomicU64::new(0);
static INTRO_UNTIL: AtomicU64 = AtomicU64::new(0);
static MAP_UNTIL: AtomicU64 = AtomicU64::new(0);

pub fn set_state_probe(probe: fn() -> HudState) {
    if PROBE.set(probe).is_err() {
        tracing::warn!("virtual HUD: a second UI state probe was refused; the first stays");
    }
}

pub fn note_movie() {
    if PROBE.get().is_some() {
        MOVIE_UNTIL.fetch_max(crate::queue::presented().saturating_add(4), Ordering::Relaxed);
    }
}

pub fn note_map_cursor() {
    MAP_UNTIL.fetch_max(crate::queue::presented().saturating_add(2), Ordering::Relaxed);
}

pub fn note_intro() {
    let frame = crate::queue::presented();
    let previous = INTRO_UNTIL.fetch_max(frame.saturating_add(4), Ordering::Relaxed);
    #[cfg(feature = "diagnostics")]
    if previous == 0 || previous < frame {
        tracing::debug!(frame, "virtual HUD intro playback detected");
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = previous;
}

pub(crate) fn sample_hud(frame: u64) {
    if let Some(probe) = PROBE.get() {
        let state = presented_state(
            probe(),
            frame,
            MOVIE_UNTIL.load(Ordering::Relaxed),
            INTRO_UNTIL.load(Ordering::Relaxed),
            MAP_UNTIL.load(Ordering::Relaxed),
        );
        #[cfg(feature = "diagnostics")]
        if FRAME.load(Ordering::Relaxed) != state as u8 {
            tracing::debug!(frame, ?state, "virtual HUD state changed");
        }
        FRAME.store(state as u8, Ordering::Relaxed);
    }
}

fn presented_state(state: HudState, frame: u64, movie_until: u64, intro_until: u64, map_until: u64) -> HudState {
    match state {
        _ if intro_until != 0 && frame <= intro_until => HudState::Video,
        HudState::Startup if movie_until != 0 && frame <= movie_until => HudState::Video,
        HudState::Pause if map_until != 0 && frame <= map_until => HudState::Map,
        state => state,
    }
}

pub(crate) fn frame() -> Frame {
    Frame {
        state: state(),
        canvas: active_virtual_size(),
        centered: !selected_edges(),
    }
}

pub(crate) fn state() -> HudState {
    match FRAME.load(Ordering::Relaxed) {
        n if n == HudState::Gameplay as u8 => HudState::Gameplay,
        n if n == HudState::Pause as u8 => HudState::Pause,
        n if n == HudState::Startup as u8 => HudState::Startup,
        n if n == HudState::Loading as u8 => HudState::Loading,
        n if n == HudState::Video as u8 => HudState::Video,
        n if n == HudState::Map as u8 => HudState::Map,
        _ => HudState::OtherMenu,
    }
}

pub fn enable_live(stage: (u32, u32)) {
    set_active_virtual_size(stage);
    LIVE.store(true, Ordering::Release);
}

pub fn live() -> bool {
    LIVE.load(Ordering::Acquire)
}

pub fn set_active_virtual_size(stage: (u32, u32)) {
    ACTIVE_STAGE.store(u64::from(stage.0) | u64::from(stage.1) << 32, Ordering::Release);
}

pub fn active_virtual_size() -> Option<(u32, u32)> {
    let value = ACTIVE_STAGE.load(Ordering::Acquire);
    (value != 0).then_some((value as u32, (value >> 32) as u32))
}

pub fn ask_placement(value: f64) {
    EDGES.store(value == 1.0, Ordering::Relaxed);
}

pub fn ask_scale(value: f64) {
    let value = if value.is_finite() { value.clamp(0.5, 1.5) as f32 } else { 1.0 };
    SCALE.store(value.to_bits(), Ordering::Relaxed);
}

/// Whether the virtual HUD is wanted for the run: on unless
/// `LARP_EXPERIMENTAL_VIRTUAL_HUD` is an off word. It applies only once
/// installed ([`active_virtual_size`]).
pub fn virtual_hud() -> bool {
    static VIRTUAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VIRTUAL.get_or_init(|| larp_core::switch::on_by_default("LARP_EXPERIMENTAL_VIRTUAL_HUD"))
}

pub(crate) fn active() -> bool {
    active_virtual_size().is_none()
        && larp_core::NATIVE_OUTPUT.get().is_some()
        && (EDGES.load(Ordering::Relaxed) || f32::from_bits(SCALE.load(Ordering::Relaxed)) != 1.0)
}

/// Virtual dimensions used for layout. A larger virtual surface makes the
/// authored UI proportionally smaller when the title maps it to the output.
/// The centered mode uses the 16:9 authored stage, while the edge mode
/// spans the actual output aspect ratio.
pub(crate) fn virtual_size(output: (u32, u32), edges: bool, scale: f32) -> Option<(u32, u32)> {
    let (width, height) = output;
    if width == 0 || height == 0 || !scale.is_finite() || !(0.5..=1.5).contains(&scale) {
        return None;
    }
    let base_height = 2160.0_f64 / f64::from(scale);
    let base_width = if edges {
        base_height * f64::from(width) / f64::from(height)
    } else {
        base_height * 16.0 / 9.0
    };
    if base_width > 16384.0 || base_height > 16384.0 {
        return None;
    }
    Some((base_width.round() as u32, base_height.round() as u32))
}

/// Whether the screen-edge layout was selected for this run.
pub fn selected_edges() -> bool {
    EDGES.load(Ordering::Relaxed)
}

/// Read the choices fixed for this run before title initialization.
pub fn selected_virtual_size(output: (u32, u32)) -> Option<(u32, u32)> {
    virtual_size(output, true, f32::from_bits(SCALE.load(Ordering::Relaxed)))
}

pub(crate) fn viewport(
    original: windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT,
    minimap: bool,
) -> Option<windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT> {
    if !active() {
        return None;
    }
    let &(width, height) = larp_core::NATIVE_OUTPUT.get()?;
    let edges = EDGES.load(Ordering::Relaxed);
    let scale = f32::from_bits(SCALE.load(Ordering::Relaxed));
    let (left, top, viewport_width, viewport_height) =
        viewport_rect((width, height), minimap, edges, scale)?;
    Some(windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT {
        TopLeftX: left,
        TopLeftY: top,
        Width: viewport_width,
        Height: viewport_height,
        ..original
    })
}

/// The interface stage (3840x2160, 16:9) is shown pillarboxed in the middle
/// of an output wider than 16:9 (21:9, 32:9).
pub(crate) fn pillarboxed(output: (u32, u32)) -> bool {
    let (width, height) = output;
    height != 0 && u64::from(width) * 9 > u64::from(height) * 16
}

/// The host topology the title's letterbox strips are drawn with: a
/// four-vertex triangle strip.
pub(crate) const TRIANGLE_STRIP: u32 = 5;

/// Whether a draw of four vertices with `topology`, given by its corners
/// in the interface stage, is one of the cinematic letterbox strips: a
/// triangle strip that fills a rectangle as wide as the stage, touching
/// its top or bottom edge, and at most a fifth of its height. The corners
/// may be in the stage's 0..1 space, in its pixels or in clip space.
///
/// The title draws these two strips over the 16:9 stage in cutscenes and
/// behind the pause menu, to letterbox the picture to 2:1. On an output
/// wider than 16:9 the 3D picture already carries the title's own
/// letterbox across the whole width, so the strips, shown only in the
/// middle, double the bars there (larpcity/larp#1266). A full-screen
/// quad from the same program (a black screen) is not a strip, and
/// neither is any other topology or a strip that does not fill its
/// bounds.
pub(crate) fn letterbox_strip(topology: u32, corners: &[(f32, f32)]) -> bool {
    if topology != TRIANGLE_STRIP
        || corners.len() != 4
        || corners.iter().any(|&(x, y)| !x.is_finite() || !y.is_finite())
    {
        return false;
    }
    let min_x = corners.iter().map(|c| c.0).fold(f32::MAX, f32::min);
    let max_x = corners.iter().map(|c| c.0).fold(f32::MIN, f32::max);
    // Into the stage's 0..1 space, y down.
    let stage: Vec<(f32, f32)> = corners
        .iter()
        .map(|&(x, y)| {
            if min_x < -0.5 {
                // Clip space: -1..1, y up.
                ((x + 1.0) / 2.0, (1.0 - y) / 2.0)
            } else if max_x > 1.5 {
                // Stage pixels.
                (x / 3840.0, y / 2160.0)
            } else {
                (x, y)
            }
        })
        .collect();
    let left = stage.iter().map(|c| c.0).fold(f32::MAX, f32::min);
    let right = stage.iter().map(|c| c.0).fold(f32::MIN, f32::max);
    let top = stage.iter().map(|c| c.1).fold(f32::MAX, f32::min);
    let bottom = stage.iter().map(|c| c.1).fold(f32::MIN, f32::max);
    const EDGE: f32 = 0.002;
    // Each vertex at a corner of the bounds: (right side, bottom side).
    let corner = |&(x, y): &(f32, f32)| {
        let right_side = if (x - left).abs() <= EDGE {
            false
        } else if (x - right).abs() <= EDGE {
            true
        } else {
            return None;
        };
        let bottom_side = if (y - top).abs() <= EDGE {
            false
        } else if (y - bottom).abs() <= EDGE {
            true
        } else {
            return None;
        };
        Some((right_side, bottom_side))
    };
    let Some(sides) = stage.iter().map(corner).collect::<Option<Vec<_>>>() else {
        return false;
    };
    // Four vertices of a strip fill their bounds when the first and the
    // last are opposite corners, and so are the middle two.
    let opposite = |a: (bool, bool), b: (bool, bool)| a.0 != b.0 && a.1 != b.1;
    let fills = opposite(sides[0], sides[3])
        && opposite(sides[1], sides[2])
        && sides[0] != sides[1]
        && sides[0] != sides[2];
    if !fills {
        return false;
    }
    let wide = left <= EDGE && right >= 1.0 - EDGE;
    let height = bottom - top;
    let thin = height > EDGE && height <= 0.2;
    let at_edge = top <= EDGE || bottom >= 1.0 - EDGE;
    wide && thin && at_edge
}

fn viewport_rect(
    output: (u32, u32),
    minimap: bool,
    selected_edges: bool,
    selected_scale: f32,
) -> Option<(f32, f32, f32, f32)> {
    let scale = if minimap { selected_scale } else { 1.0 };
    let edges = minimap && selected_edges;
    let (stage_width, stage_height) = virtual_size(output, edges, 1.0)?;
    let (width, height) = output;
    let ratio = (height as f32 * stage_width as f32) / (width as f32 * stage_height as f32);
    virtual_size(output, edges, scale)?;
    let left = if edges { 0.0 } else { 1920.0 * (1.0 - ratio) };
    Some((
        left,
        2160.0 * (1.0 - scale),
        3840.0 * ratio * scale,
        2160.0 * scale,
    ))
}

#[cfg(test)]
mod tests {
    use super::{HudState, TRIANGLE_STRIP, letterbox_strip, pillarboxed, presented_state, viewport_rect, virtual_hud_said, virtual_size};

    #[test]
    fn only_outputs_wider_than_16_9_pillarbox_the_stage() {
        assert!(pillarboxed((5120, 1440)));
        assert!(pillarboxed((3440, 1440)));
        assert!(pillarboxed((2560, 1080)));
        assert!(!pillarboxed((2560, 1440)));
        assert!(!pillarboxed((3840, 2160)));
        assert!(!pillarboxed((1920, 1200)));
        assert!(!pillarboxed((5120, 0)));
    }

    /// The 2:1 strips of a cutscene, 120 of 2160 rows each, as the title
    /// draws them: a triangle strip, corners in the order measured in game
    /// (top left, bottom left, top right, bottom right).
    #[test]
    fn the_cutscene_strips_are_letterbox_strips_in_any_space() {
        let strip = |l: f32, t: f32, r: f32, b: f32| [(l, t), (l, b), (r, t), (r, b)];
        let h = 120.0 / 2160.0;
        assert!(letterbox_strip(TRIANGLE_STRIP, &strip(0.0, 0.0, 1.0, h)));
        assert!(letterbox_strip(TRIANGLE_STRIP, &strip(0.0, 1.0 - h, 1.0, 1.0)));
        assert!(letterbox_strip(TRIANGLE_STRIP, &strip(0.0, 0.0, 3840.0, 120.0)));
        assert!(letterbox_strip(TRIANGLE_STRIP, &strip(0.0, 2040.0, 3840.0, 2160.0)));
        // Clip space, y up: the top strip.
        assert!(letterbox_strip(TRIANGLE_STRIP, &strip(-1.0, 1.0, 1.0, 1.0 - 2.0 * h)));
        // The other strip order that fills the rectangle.
        assert!(letterbox_strip(TRIANGLE_STRIP, &[(0.0, 0.0), (1.0, 0.0), (0.0, h), (1.0, h)]));
    }

    #[test]
    fn other_quads_of_the_program_are_drawn() {
        let strip = |l: f32, t: f32, r: f32, b: f32| [(l, t), (l, b), (r, t), (r, b)];
        let draw = |corners: &[(f32, f32)]| letterbox_strip(TRIANGLE_STRIP, corners);
        // A black screen, a panel, a strip in the middle, a narrow strip.
        assert!(!draw(&strip(0.0, 0.0, 1.0, 1.0)));
        assert!(!draw(&strip(0.0, 0.0, 3840.0, 2160.0)));
        assert!(!draw(&strip(0.1, 0.1, 0.4, 0.9)));
        assert!(!draw(&strip(0.0, 0.45, 1.0, 0.55)));
        assert!(!draw(&strip(0.0, 0.0, 0.5, 0.05)));
        assert!(!draw(&strip(0.0, 0.0, 1.0, 0.0)));
        assert!(!draw(&[(0.0, 0.0), (1.0, 0.0), (0.0, 0.05)]));
        assert!(!draw(&strip(0.0, 0.0, f32::NAN, 0.05)));
    }

    /// Four vertices with the strips' bounds, but not a strip filling them.
    #[test]
    fn four_vertices_that_do_not_fill_the_strip_are_drawn() {
        let h = 120.0 / 2160.0;
        let corners = [(0.0, 0.0), (0.0, h), (1.0, 0.0), (1.0, h)];
        // Other topologies: a triangle list (one triangle and a vertex
        // left over), points, lines, and the console's fans and quads.
        for topology in [1, 2, 3, 4, 6, 19] {
            assert!(!letterbox_strip(topology, &corners), "topology {topology}");
        }
        // Corners in perimeter order: the strip is a bow tie.
        assert!(!letterbox_strip(TRIANGLE_STRIP, &[(0.0, 0.0), (1.0, 0.0), (1.0, h), (0.0, h)]));
        // A vertex inside the bounds: two triangles that miss part of them.
        assert!(!letterbox_strip(TRIANGLE_STRIP, &[(0.0, 0.0), (0.0, h), (0.5, 0.02), (1.0, h)]));
        // A corner twice: one triangle.
        assert!(!letterbox_strip(TRIANGLE_STRIP, &[(0.0, 0.0), (0.0, h), (0.0, h), (1.0, 0.0)]));
    }

    #[test]
    fn recent_video_only_marks_startup_and_leaves_composed_loading_alone() {
        assert_eq!(presented_state(HudState::Startup, 0, 0, 0, 0), HudState::Startup);
        assert_eq!(presented_state(HudState::Startup, 8, 8, 0, 0), HudState::Video);
        assert_eq!(presented_state(HudState::Startup, 9, 8, 0, 0), HudState::Startup);
        assert_eq!(presented_state(HudState::Loading, 8, 8, 0, 0), HudState::Loading);
    }

    #[test]
    fn decoded_intro_does_not_depend_on_the_startup_hud_phase() {
        assert_eq!(presented_state(HudState::OtherMenu, 8, 0, 8, 0), HudState::Video);
        assert_eq!(presented_state(HudState::OtherMenu, 9, 0, 8, 0), HudState::OtherMenu);
        assert_eq!(presented_state(HudState::Loading, 8, 0, 8, 0), HudState::Video);
        assert_eq!(presented_state(HudState::Loading, 9, 0, 8, 0), HudState::Loading);
    }

    #[test]
    fn map_cursor_signal_cannot_reclassify_gameplay_or_a_closed_map() {
        assert_eq!(presented_state(HudState::Pause, 8, 0, 0, 8), HudState::Map);
        assert_eq!(presented_state(HudState::Pause, 9, 0, 0, 8), HudState::Pause);
        assert_eq!(presented_state(HudState::Gameplay, 8, 0, 0, 8), HudState::Gameplay);
    }

    #[test]
    fn virtual_dimensions_preserve_layout_across_aspects_and_scales() {
        assert_eq!(virtual_size((3440, 1440), false, 1.0), Some((3840, 2160)));
        assert_eq!(virtual_size((3440, 1440), true, 1.0), Some((5160, 2160)));
        assert_eq!(virtual_size((3440, 1440), true, 0.75), Some((6880, 2880)));
        assert_eq!(virtual_size((5120, 1440), true, 1.0), Some((7680, 2160)));
        assert_eq!(virtual_size((2560, 1440), true, 1.0), Some((3840, 2160)));
        assert_eq!(virtual_size((0, 1440), true, 1.0), None);
        assert_eq!(virtual_size((3440, 1440), true, f32::NAN), None);
        assert_eq!(virtual_size((16384, 360), true, 0.5), None);
    }

    #[test]
    fn screen_edge_radar_uses_the_selected_ultrawide_viewport() {
        assert_eq!(
            viewport_rect((3440, 1440), true, true, 1.0),
            Some((0.0, 0.0, 3840.0, 2160.0)),
        );
        assert_eq!(
            viewport_rect((3440, 1440), true, true, 0.75),
            Some((0.0, 540.0, 2880.0, 1620.0)),
        );
        assert_eq!(
            viewport_rect((5120, 1440), true, true, 1.0),
            Some((0.0, 0.0, 3840.0, 2160.0)),
        );
        assert_eq!(
            viewport_rect((3840, 2160), true, true, 1.0),
            viewport_rect((3840, 2160), true, false, 1.0),
        );
        let (left, top, width, height) = viewport_rect((3440, 1440), true, false, 1.0).unwrap();
        assert!((left - 491.16).abs() < 0.02);
        assert_eq!(top, 0.0);
        assert!((width - 2857.67).abs() < 0.02);
        assert_eq!(height, 2160.0);
        assert_eq!(
            viewport_rect((3440, 1440), false, true, 1.0),
            viewport_rect((3440, 1440), false, false, 1.0),
        );
    }

    #[test]
    fn viewport_geometry_covers_portrait_bars_and_changed_output_sizes() {
        assert_eq!(
            viewport_rect((1440, 2560), true, true, 1.0),
            Some((0.0, 0.0, 3840.0, 2160.0)),
        );

        let (pillarbox_left, _, pillarbox_width, _) =
            viewport_rect((2560, 1080), true, false, 1.0).unwrap();
        assert!((pillarbox_left - 480.0).abs() < 0.02);
        assert!((pillarbox_width - 2880.0).abs() < 0.02);
        let (letterbox_left, _, letterbox_width, _) =
            viewport_rect((2560, 1600), true, false, 1.0).unwrap();
        assert!((letterbox_left + 213.33).abs() < 0.02);
        assert!((letterbox_width - 4266.67).abs() < 0.02);

        let original = viewport_rect((3440, 1440), true, false, 1.0).unwrap();
        let resized = viewport_rect((5120, 1440), true, false, 1.0).unwrap();
        assert_ne!(original, resized);
        assert!((resized.0 - 960.0).abs() < 0.02);
        assert!((resized.2 - 1920.0).abs() < 0.02);
    }
}
