//! Experimental minimap placement and scale, applied before HUD composition.
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

static EDGES: AtomicBool = AtomicBool::new(false);
static SCALE: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static LIVE: AtomicBool = AtomicBool::new(false);
static ACTIVE_STAGE: AtomicU64 = AtomicU64::new(0);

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

/// `LARP_EXPERIMENTAL_VIRTUAL_HUD=1`: the experimental virtual HUD, read
/// once for the run. Every reader of the switch asks here, so all agree.
pub fn virtual_hud() -> bool {
    static VIRTUAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VIRTUAL.get_or_init(|| {
        let value = std::env::var("LARP_EXPERIMENTAL_VIRTUAL_HUD").ok();
        virtual_hud_said(value.as_deref())
    })
}

fn virtual_hud_said(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

pub(crate) fn active() -> bool {
    !virtual_hud()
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
    virtual_size(
        output,
        EDGES.load(Ordering::Relaxed),
        f32::from_bits(SCALE.load(Ordering::Relaxed)),
    )
}

pub(crate) fn viewport(
    original: windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT,
    minimap: bool,
) -> Option<windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT> {
    if !active() { return None; }
    let &(width, height) = larp_core::NATIVE_OUTPUT.get()?;
    let (stage_width, stage_height) = virtual_size((width, height), false, 1.0)?;
    let ratio = (height as f32 * stage_width as f32) / (width as f32 * stage_height as f32);
    let scale = if minimap { f32::from_bits(SCALE.load(Ordering::Relaxed)) } else { 1.0 };
    let edges = minimap && EDGES.load(Ordering::Relaxed);
    virtual_size((width, height), edges, scale)?;
    let left = if edges { 0.0 } else { 1920.0 * (1.0 - ratio) };
    Some(windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT {
        TopLeftX: left,
        TopLeftY: 2160.0 * (1.0 - scale),
        Width: 3840.0 * ratio * scale,
        Height: 2160.0 * scale,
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

#[cfg(test)]
mod tests {
    use super::{TRIANGLE_STRIP, letterbox_strip, pillarboxed, virtual_hud_said, virtual_size};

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

    /// cmd keeps the space in `set LARP_EXPERIMENTAL_VIRTUAL_HUD=1 && larp ...`.
    #[test]
    fn the_virtual_hud_switch_ignores_surrounding_whitespace() {
        for on in ["1", "1 ", " 1", "1\r\n"] {
            assert!(virtual_hud_said(Some(on)), "{on:?} turns it on");
        }
        for off in ["0", "", " ", "10", "on"] {
            assert!(!virtual_hud_said(Some(off)), "{off:?} leaves it off");
        }
        assert!(!virtual_hud_said(None));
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
}
