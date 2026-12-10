//! The reflections' hit distance for DLSS Ray Reconstruction
//! (Local change, from larp-dilih 1.3.)
//! (on with ray reconstruction; `LARP_RR_SPECULAR=0` turns it off).
//!
//! Without specular motion vectors or a specular hit distance, ray
//! reconstruction moves reflections with the surface's own motion vectors,
//! and a reflection that moves otherwise (the reflected scene, while the
//! camera turns) smears. NGX takes either; with the hit distance (the world
//! distance from the primary surface to the reflected hit, FP16's largest on
//! the sky) it works the reflected motion out from depth, world normals and
//! the camera matrices it already gets (`crate::dlss`).
//!
//! The title computes that distance: its reflections' trace
//! (`RaytraceVBuffer_RayBinning_ShaderBinning_Mixed`, and the `_WithFar`
//! variant) writes each traced pixel's committed t to the texture at entry
//! 18 of a view table (byte 576), -1 where the ray found nothing; entries 17
//! and 19 of the same table are its other per-pixel outputs. At each such
//! dispatch the texture is noted ([`traced`]); at the evaluation a small
//! pass of ours ([`record`]) reads it into an R32F texture of the render
//! size (scaled if the trace runs at a lower resolution than the G-buffer,
//! misses and non-positive values as 65504), which is handed over as
//! `DLSSD.SpecularHitDistance`. Where anything is missing the parameter is
//! null and ray reconstruction works as without the switch.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use crate::object::This;

/// The reflections' trace programs, in the order they are preferred: the
/// main one, then the `_WithFar` variant.
const TRACES: [&str; 2] = ["41d9434155880e8a", "6d7fe7745ab9c6d8"];
/// The table entry (32-byte view slots) of the hit distance.
const HIT_ENTRY: u32 = 18;
/// Frames a trace's texture stays good for (the evaluation is in the frame
/// of the trace, or the one after when the frame counter turned between).
const FRESH_FRAMES: u64 = 1;
const GROUP: u32 = 8;
/// Descriptor heaps in turn: one per evaluation (as `crate::rrdecode`).
const HEAPS: usize = 16;

const ROOT: &str = "RootConstants(num32BitConstants=6, b0), DescriptorTable(SRV(t0), UAV(u0))";

const SOURCE: &str = r#"
cbuffer Constants : register(b0)
{
    uint width;
    uint height;
    float2 scale;
    uint2 last;
};
Texture2D<float4> hit_in : register(t0);
RWTexture2D<float> hit_out : register(u0);

[RootSignature(LARP_RR_HIT_ROOT)]
[numthreads(8, 8, 1)]
void larp_rr_hit(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= width || id.y >= height)
        return;
    uint2 at = min(uint2((float2(id.xy) + 0.5) * scale), last);
    float t = hit_in[at].x;
    // The title's miss is -1; ray reconstruction's sky is FP16's largest (NaN fails the test too).
    hit_out[id.xy] = t > 0.0 ? min(t, 65504.0) : 65504.0;
}
"#;

fn source() -> String {
    format!("#define LARP_RR_HIT_ROOT \"{ROOT}\"\n{SOURCE}")
}

/// Whether the hit distance is on: by default, `LARP_RR_SPECULAR=0` (or `off`) turns it off.
fn parse(value: Option<&str>) -> bool {
    matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), None | Some("" | "hitdist" | "1"))
}

/// The switch (read once).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = std::env::var("LARP_RR_SPECULAR").ok();
        let on = parse(value.as_deref());
        if !on && let Some(v) = value.as_deref().map(str::trim).filter(|v| !matches!(v.to_ascii_lowercase().as_str(), "" | "0" | "off")) {
            tracing::warn!(value = v, "LARP_RR_SPECULAR: only `hitdist` is known (specular motion vectors are not made); off");
        }
        on
    })
}

/// Which of [`TRACES`] `p` runs, while the switch is on and ray
/// reconstruction watches the G-buffer.
pub(crate) fn trace_of(p: &crate::pipeline::host::HostPipeline) -> Option<usize> {
    if !on() || !crate::gbuffer::watching() {
        return None;
    }
    p.stages
        .iter()
        .find_map(|s| TRACES.iter().position(|t| *t == s.shader.hash))
}

/// Per trace: the title texture of its last dispatch and the frame.
static SEEN: Mutex<[Option<(usize, u64)>; TRACES.len()]> = Mutex::new([None; TRACES.len()]);

/// The texture at [`HIT_ENTRY`] of the table (root parameter) whose entries
/// 17, 18 and 19 are all textures under unordered access: `(slot, entry,
/// texture)` of each such view.
fn hit_texture(uavs: &[(u8, u32, usize)]) -> Option<usize> {
    let has = |slot: u8, entry: u32| uavs.iter().any(|&(s, e, _)| s == slot && e == entry);
    uavs.iter()
        .find(|&&(s, e, _)| e == HIT_ENTRY && has(s, HIT_ENTRY - 1) && has(s, HIT_ENTRY + 1))
        .map(|&(_, _, r)| r)
}

/// A dispatch of trace `i` with the views its tables name: its hit distance
/// texture is noted.
pub(crate) fn traced(i: usize, views: &[crate::descriptor::TableView]) {
    let uavs: Vec<(u8, u32, usize)> = views
        .iter()
        .filter_map(|n| match crate::descriptor::texture_of(&n.view) {
            Some((r, true)) => Some((n.slot, n.entry, r)),
            _ => None,
        })
        .collect();
    let Some(found) = hit_texture(&uavs) else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            let named: Vec<String> = uavs.iter().map(|(s, e, _)| format!("{s}/{e}")).collect();
            tracing::warn!(
                trace = TRACES[i],
                uav_textures = named.join(" "),
                "LARP_RR_SPECULAR: the reflections' trace has no hit distance texture where it was found \
                 (entry {HIT_ENTRY} of a table with 17 and 19); ray reconstruction gets none (said once)"
            );
        }
        return;
    };
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    // The title takes turns between a few textures a frame: a line per new
    // (trace, size, format), not per change of texture.
    let mut said = SAID_TEXTURES.lock().unwrap_or_else(|e| e.into_inner());
    if said.recent(i, found)
        && let Some(t) = crate::resource::host_resource(found as This)
    {
        // SAFETY: a live texture.
        let d = unsafe { t.GetDesc() };
        if said.first(i, d.Width, d.Height, d.Format.0) {
            tracing::info!(
                trace = TRACES[i],
                size = format_args!("{}x{}", d.Width, d.Height),
                format = d.Format.0,
                "LARP_RR_SPECULAR: the reflections' hit distance texture found \
                 (said once per trace, size and format)"
            );
        }
    }
    drop(said);
    seen[i] = Some((found, crate::frame::current()));
}

/// Textures seen lately per trace (so a texture the title takes turns with
/// is not looked up again), and the (trace, size, format) already said.
struct Said {
    recent: [[usize; RECENT]; TRACES.len()],
    next: [usize; TRACES.len()],
    kinds: Vec<(usize, u64, u32, i32)>,
}

/// Textures a trace remembers (the title takes turns with about 3).
const RECENT: usize = 4;
/// At most this many (trace, size, format) lines; past it, none.
const KINDS: usize = 32;

impl Said {
    const fn new() -> Self {
        Self {
            recent: [[0; RECENT]; TRACES.len()],
            next: [0; TRACES.len()],
            kinds: Vec::new(),
        }
    }

    /// Whether `texture` is new to trace `i` among its last [`RECENT`]
    /// (then remembered).
    fn recent(&mut self, i: usize, texture: usize) -> bool {
        if texture == 0 || self.recent[i].contains(&texture) {
            return false;
        }
        self.recent[i][self.next[i] % RECENT] = texture;
        self.next[i] = self.next[i].wrapping_add(1);
        true
    }

    /// Whether (trace, size, format) is said for the first time (then
    /// remembered).
    fn first(&mut self, i: usize, width: u64, height: u32, format: i32) -> bool {
        let kind = (i, width, height, format);
        if self.kinds.len() >= KINDS || self.kinds.contains(&kind) {
            return false;
        }
        self.kinds.push(kind);
        true
    }
}

static SAID_TEXTURES: Mutex<Said> = Mutex::new(Said::new());

/// The trace texture to read at frame `now`: the first of [`TRACES`] seen
/// within [`FRESH_FRAMES`].
fn fresh(seen: &[Option<(usize, u64)>], now: u64) -> Option<usize> {
    seen.iter()
        .flatten()
        .find(|(_, f)| now.saturating_sub(*f) <= FRESH_FRAMES)
        .map(|&(r, _)| r)
}

/// The format the pass reads the trace texture through: a float one, typed
/// where the texture is typeless; none for an integer or normalised format
/// (not a distance).
fn view_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_FLOAT => Some(DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_R16_FLOAT => Some(DXGI_FORMAT_R16_FLOAT),
        DXGI_FORMAT_R32G32_TYPELESS | DXGI_FORMAT_R32G32_FLOAT => Some(DXGI_FORMAT_R32G32_FLOAT),
        DXGI_FORMAT_R16G16_TYPELESS | DXGI_FORMAT_R16G16_FLOAT => Some(DXGI_FORMAT_R16G16_FLOAT),
        DXGI_FORMAT_R32G32B32A32_TYPELESS | DXGI_FORMAT_R32G32B32A32_FLOAT => {
            Some(DXGI_FORMAT_R32G32B32A32_FLOAT)
        }
        DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT => {
            Some(DXGI_FORMAT_R16G16B16A16_FLOAT)
        }
        DXGI_FORMAT_R11G11B10_FLOAT => Some(DXGI_FORMAT_R11G11B10_FLOAT),
        _ => None,
    }
}

struct Pass {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

/// The pass once made; the first ask makes it on a thread of its own (as
/// `crate::rrdecode`), a failure stays absent (said once).
fn pass() -> Option<&'static Pass> {
    static MADE: OnceLock<Option<Pass>> = OnceLock::new();
    static STARTED: AtomicBool = AtomicBool::new(false);
    if let Some(made) = MADE.get() {
        return made.as_ref();
    }
    if !STARTED.swap(true, Relaxed) {
        let spawned = std::thread::Builder::new()
            .name("larp-rr-hit-compile".into())
            .spawn(|| {
                let _ = MADE.set(make());
            });
        if spawned.is_err() {
            let _ = MADE.set(None);
        }
    }
    None
}

fn make() -> Option<Pass> {
    let host = crate::host::host()?;
    let code = match crate::host::compile(&source(), s!("larp_rr_hit"), s!("cs_5_1")) {
        Ok(code) => code,
        Err(e) => {
            tracing::warn!(error = %e, "LARP_RR_SPECULAR: the hit distance shader did not compile");
            return None;
        }
    };
    // SAFETY: the code's own bytes, the root signature inside it; plain creations.
    let made = unsafe {
        host.device
            .CreateRootSignature::<ID3D12RootSignature>(0, &code)
            .and_then(|root| {
                let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                };
                let pso = host
                    .device
                    .CreateComputePipelineState::<ID3D12PipelineState>(&desc)?;
                Ok(Pass { root, pso })
            })
    };
    match made {
        Ok(pass) => Some(pass),
        Err(e) => {
            tracing::warn!(error = %e, "LARP_RR_SPECULAR: the hit distance pass was not made");
            None
        }
    }
}

/// Our hit distance texture at a size; every list that names it holds a
/// share until it has run.
pub(crate) struct Output {
    size: [u32; 2],
    pub texture: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Output {}
// SAFETY: as above.
unsafe impl Sync for Output {}

static OUTPUT: Mutex<Option<Arc<Output>>> = Mutex::new(None);
struct Heaps(Vec<ID3D12DescriptorHeap>);
// SAFETY: as above.
unsafe impl Send for Heaps {}
static HEAP_LIST: Mutex<Heaps> = Mutex::new(Heaps(Vec::new()));
static NEXT_HEAP: AtomicUsize = AtomicUsize::new(0);

/// Why the last evaluation got no hit distance (`None`: it got one); a line
/// when that changes.
static LAST_WHY: Mutex<Option<&'static str>> = Mutex::new(Some(""));

/// The hit distance for a `render`-sized evaluation on `list` whose
/// G-buffer is `gbuffer` large, recorded now; none (said when the reason
/// changes) where it cannot be made. Leaves the list's heaps, root
/// signature and pipeline changed, as `crate::rrdecode::record`.
pub(crate) fn record(
    list: &crate::host::HostList,
    gbuffer: [u32; 2],
    render: [u32; 2],
) -> Option<Arc<Output>> {
    let made = make_on(list, gbuffer, render);
    let why = made.as_ref().err().copied();
    let mut last = LAST_WHY.lock().unwrap_or_else(|e| e.into_inner());
    if *last != why {
        *last = why;
        match why {
            Some(why) => {
                tracing::info!("LARP_RR_SPECULAR: no hit distance for ray reconstruction ({why})")
            }
            None => tracing::info!(
                "LARP_RR_SPECULAR: ray reconstruction gets the reflections' hit distance"
            ),
        }
    }
    made.ok()
}

fn make_on(
    list: &crate::host::HostList,
    gbuffer: [u32; 2],
    render: [u32; 2],
) -> Result<Arc<Output>, &'static str> {
    let pass = pass().ok_or("the hit distance pass is not made (yet)")?;
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let found = {
        let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        fresh(&*seen, crate::frame::current()).ok_or("no reflection trace in the last frame")?
    };
    if !crate::resource::is_resource(found as This) {
        return Err("the hit distance texture is gone");
    }
    let input = crate::dlss::input_resource(list, found as This)
        .ok_or("the hit distance texture has no host copy")?;
    // SAFETY: a live texture.
    let d = unsafe { input.GetDesc() };
    if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || d.SampleDesc.Count > 1 {
        return Err("the hit distance texture is not a plain 2D texture");
    }
    let format =
        view_format(d.Format).ok_or("the hit distance texture's format is not a float one")?;
    let size = [d.Width as u32, d.Height];
    let scale = [
        size[0] as f32 / gbuffer[0].max(1) as f32,
        size[1] as f32 / gbuffer[1].max(1) as f32,
    ];
    let output = {
        let mut slot = OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref().filter(|o| o.size == render) {
            Some(o) => o.clone(),
            None => {
                let made = Arc::new(Output {
                    size: render,
                    texture: crate::rrdecode::output(device, render, DXGI_FORMAT_R32_FLOAT)?,
                });
                // The old one goes once the lists that named it have run.
                *slot = Some(made.clone());
                made
            }
        }
    };
    let heap = {
        let mut heaps = HEAP_LIST.lock().unwrap_or_else(|e| e.into_inner());
        while heaps.0.len() < HEAPS {
            // SAFETY: plain creation.
            let made = unsafe {
                device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 2,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
            };
            heaps
                .0
                .push(made.map_err(|_| "no descriptor heap for the hit distance")?);
        }
        heaps.0[NEXT_HEAP.fetch_add(1, Relaxed) % HEAPS].clone()
    };
    let words: [u32; 6] = [
        render[0],
        render[1],
        scale[0].to_bits(),
        scale[1].to_bits(),
        size[0].saturating_sub(1),
        size[1].saturating_sub(1),
    ];
    let read = crate::rrdecode::READ;
    let l = &list.list;
    // SAFETY: an open list; views of live textures in a heap no frame in
    // flight reads (taken in turn); the output goes from READ to unordered
    // access and back around the dispatch.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
            as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV {
                    MipLevels: 1,
                    ..Default::default()
                },
            },
        };
        device.CreateShaderResourceView(Some(input), Some(&srv), cpu);
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_FLOAT,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV {
                    MipSlice: 0,
                    PlaneSlice: 0,
                },
            },
        };
        device.CreateUnorderedAccessView(
            Some(&output.texture),
            None::<&ID3D12Resource>,
            Some(&uav),
            D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: cpu.ptr + step,
            },
        );
        let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        l.ResourceBarrier(&[crate::host::transition(&output.texture, read, unordered)]);
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pso);
        l.SetComputeRoot32BitConstants(0, 6, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.Dispatch(render[0].div_ceil(GROUP), render[1].div_ceil(GROUP), 1);
        l.ResourceBarrier(&[crate::host::transition(&output.texture, unordered, read)]);
    }
    list.hold(Box::new(output.clone()));
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_takes_hitdist_only() {
        assert!(parse(Some("hitdist")) && parse(Some(" HitDist ")) && parse(Some("1")));
        assert!(parse(None) && parse(Some("")));
        assert!(!parse(Some("0")) && !parse(Some("off")) && !parse(Some("mvec")));
    }

    #[test]
    fn the_hit_texture_is_entry_18_beside_17_and_19() {
        // Table 1 has 17, 18, 19; table 2 has a lone 18.
        let uavs = [
            (2, 18, 0xB),
            (1, 17, 0xA1),
            (1, 18, 0xA2),
            (1, 19, 0xA3),
            (1, 20, 0xA4),
        ];
        assert_eq!(hit_texture(&uavs), Some(0xA2));
        assert_eq!(hit_texture(&[(1, 17, 1), (1, 18, 2)]), None);
        assert_eq!(hit_texture(&[(1, 17, 1), (2, 18, 2), (1, 19, 3)]), None);
    }

    #[test]
    fn a_texture_line_is_said_once_per_kind() {
        let mut said = Said::new();
        // Three textures in turn, frame after frame: each new once.
        let mut new = 0;
        for _ in 0..30 {
            for t in [0x10, 0x20, 0x30] {
                new += said.recent(0, t) as usize;
            }
        }
        assert_eq!(new, 3);
        // The other trace keeps its own.
        assert!(said.recent(1, 0x10));
        // A fifth texture pushes the oldest out.
        assert!(said.recent(0, 0x40) && said.recent(0, 0x50) && said.recent(0, 0x10));
        assert!(!said.recent(0, 0));
        // Same size and format: one line; another size: another.
        assert!(said.first(0, 1920, 1080, 41));
        assert!(!said.first(0, 1920, 1080, 41));
        assert!(said.first(0, 960, 540, 41) && said.first(1, 1920, 1080, 41));
        for w in 0..100 {
            said.first(0, w, 1, 41);
        }
        assert_eq!(said.kinds.len(), KINDS);
    }

    #[test]
    fn the_main_trace_wins_while_fresh() {
        let seen = [Some((1, 10)), Some((2, 12))];
        assert_eq!(fresh(&seen, 11), Some(1));
        assert_eq!(fresh(&seen, 12), Some(2));
        assert_eq!(fresh(&[None, None], 12), None);
        assert_eq!(fresh(&[Some((1, 10)), None], 12), None);
    }

    #[test]
    fn only_float_formats_are_read() {
        assert_eq!(
            view_format(DXGI_FORMAT_R32_TYPELESS),
            Some(DXGI_FORMAT_R32_FLOAT)
        );
        assert_eq!(
            view_format(DXGI_FORMAT_R16_FLOAT),
            Some(DXGI_FORMAT_R16_FLOAT)
        );
        assert_eq!(view_format(DXGI_FORMAT_R32_UINT), None);
        assert_eq!(view_format(DXGI_FORMAT_R8G8B8A8_UNORM), None);
    }

    #[test]
    fn the_shader_keeps_its_root_and_sky() {
        let s = source();
        assert!(s.contains(&format!("#define LARP_RR_HIT_ROOT \"{ROOT}\"")));
        assert!(s.contains("65504.0") && s.contains(&format!("[numthreads({GROUP}, {GROUP}, 1)]")));
    }
}
