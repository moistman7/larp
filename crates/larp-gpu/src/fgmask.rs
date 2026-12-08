//! Local change: under Streamline's DLSS frame generation, the player and the
//! interface are given to it as the frame's interface layer
//! (`kBufferTypeUIColorAndAlpha`), so every generated frame shows them as the
//! real frame has them instead of making them up.
//!
//! A third-person camera keeps the player near the middle of the screen while
//! a fast turn swings the scenery behind them a long way between two of the
//! title's frames (33 ms at its 30 fps): what frame generation guesses there
//! breaks the player up, though the scenery itself comes out well. Here a
//! point is the player's (or something carried along with the camera as
//! they are) when it is near the camera (`NEAR_M`) and hardly moves on the
//! screen (`SLOW_PX` from one frame to the next); a point the interface plane
//! covers is the interface's. Those points are copied from the window's
//! picture into the layer, opaque; elsewhere it is clear, and the scenery
//! stays generated.
//!
//! `LARP_FG_KEEP_PLAYER=0` leaves it out; `=show` tints what is kept red, to
//! see the mask while playing.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// Nearer than this (metres, view depth) a point may be the player's.
const NEAR_M: f32 = 8.0;
/// A point that moves less than this many window pixels from the frame
/// before is carried along with the camera.
const SLOW_PX: f32 = 20.0;
/// The kept part reaches this many window pixels past the player's outline:
/// the strip a fast turn uncovers there is where generated frames break up.
const REACH_PX: f32 = 20.0;

const SOURCE: &str = r#"
Texture2D<float4> picture : register(t0);
Texture2D<float4> depth : register(t1);
Texture2D<float4> vectors : register(t2);
Texture2D<float4> ui : register(t3);
cbuffer Params : register(b0) {
    float2 size;          // the window's picture, pixels
    float2 depth_size;    // the part of the depth texture in use
    float2 vectors_size;  // the part of the vector texture in use
    float2 to_window_px;  // vector units to window pixels, each axis
    float near_plane;
    float far_plane;
    float near_m;
    float slow_px;
    uint flags;           // 1 depth inverted, 2 an interface plane, 4 tint, 8 test (left half kept, blue)
    float reach_px;
};
struct Corner {
    float4 at : SV_Position;
    float2 uv : TEXCOORD0;
};
Corner corner(uint i : SV_VertexID) {
    Corner c;
    c.uv = float2(float(i & 1), float(i >> 1)) * 2.0;
    c.at = float4(c.uv.x * 2.0 - 1.0, 1.0 - c.uv.y * 2.0, 0.0, 1.0);
    return c;
}
// View depth in metres of a depth value.
float metres(float d) {
    float n = near_plane, f = far_plane;
    if ((flags & 1u) != 0u) {
        // Reversed: d = n (f - z) / (z (f - n)).
        return n * f / max(d * (f - n) + n, 1e-9);
    }
    // d = f (z - n) / (z (f - n)).
    return n * f / max(f - d * (f - n), 1e-9);
}
// A point of the player's: near the camera and carried along with it.
bool player(float2 uv) {
    float d = depth.Load(int3(min(int2(uv * depth_size), int2(depth_size) - 1), 0)).r;
    float2 mv = vectors.Load(int3(min(int2(uv * vectors_size), int2(vectors_size) - 1), 0)).xy;
    return all(isfinite(mv)) && metres(d) < near_m && length(mv * to_window_px) < slow_px;
}
float4 kept(Corner c) : SV_Target {
    float2 uv = saturate(c.uv);
    int2 at = int2(uv * size);
    float4 colour = picture.Load(int3(min(at, int2(size) - 1), 0));
    if ((flags & 8u) != 0u && uv.x < 0.5) return float4(lerp(colour.rgb, float3(0.0, 0.0, 1.0), 0.5), 1.0);
    float keep = 0.0;
    if ((flags & 2u) != 0u) {
        uint w, h;
        ui.GetDimensions(w, h);
        if (w > 0 && h > 0) {
            float a = ui.Load(int3(min(int2(uv * float2(w, h)), int2(w - 1, h - 1)), 0)).a;
            if (a > 0.02) keep = 1.0;
        }
    }
    if (keep == 0.0 && depth_size.x > 0.0 && vectors_size.x > 0.0) {
        // The point, or one within reach of it: the player's outline and
        // the strip around it.
        static const float2 RING[8] = {
            float2(1, 0), float2(-1, 0), float2(0, 1), float2(0, -1),
            float2(0.7071, 0.7071), float2(-0.7071, 0.7071), float2(0.7071, -0.7071), float2(-0.7071, -0.7071),
        };
        if (player(uv)) keep = 1.0;
        [unroll] for (int r = 1; r <= 2 && keep == 0.0; r++) {
            [unroll] for (int i = 0; i < 8; i++) {
                float2 q = uv + RING[i] * (reach_px * 0.5 * r) / size;
                if (all(q >= 0.0) && all(q <= 1.0) && player(q)) { keep = 1.0; break; }
            }
        }
    }
    if (keep == 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    if ((flags & 4u) != 0u) colour.rgb = lerp(colour.rgb, float3(1.0, 0.0, 0.0), 0.5);
    return float4(colour.rgb, 1.0);
}
"#;

const CONSTANTS: usize = 15;
const EACH: u32 = 4;
const VIEWS: u32 = EACH * 8;

/// What the title gave its upscaler this frame, as the mask reads it.
pub(crate) struct Inputs {
    pub depth: ID3D12Resource,
    pub vectors: ID3D12Resource,
    pub render: [u32; 2],
    pub vectors_size: [u32; 2],
    pub vectors_scale: [f32; 2],
    pub planes: [f32; 2],
    pub depth_inverted: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Off,
    On,
    Show,
    /// The left half kept whatever it is (tinted blue), the right as `Show`:
    /// whether Streamline shows the layer at all, and the mask.
    Test,
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("LARP_FG_KEEP_PLAYER").ok().as_deref().map(str::trim) {
            Some("0" | "off" | "false" | "no") => Mode::Off,
            Some("show") => Mode::Show,
            Some("test") => Mode::Test,
            _ => Mode::On,
        };
        tracing::info!(
            mode = match mode {
                Mode::Off => "off",
                Mode::On => "on",
                Mode::Show => "on, tinted red",
                Mode::Test => "test: left half kept (blue), right half the mask (red)",
            },
            near_m = NEAR_M,
            slow_px = SLOW_PX,
            reach_px = REACH_PX,
            "frame generation: the player and the interface kept as the real frame has them (Streamline's interface layer)"
        );
        mode
    })
}

struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    made: Mutex<Vec<(i32, Option<ID3D12PipelineState>)>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

struct Textures {
    /// A copy of the window's picture, readable by the pass.
    picture: ID3D12Resource,
    /// The interface layer tagged for Streamline, at rest in
    /// `NON_PIXEL_SHADER_RESOURCE`.
    layer: ID3D12Resource,
    made_for: (u64, u32, i32),
}

// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for Textures {}

static TEXTURES: Mutex<Option<Textures>> = Mutex::new(None);
/// The layer was drawn for the present about to be made.
static DRAWN: AtomicBool = AtomicBool::new(false);

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| match Pass::new(device) {
        Ok(pass) => Some(pass),
        Err(e) => {
            tracing::warn!(error = %e, "frame generation: no pass to keep the player with");
            None
        }
    })
    .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: EACH,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: CONSTANTS as u32 },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at live data; the blob's bytes are
        // used before it is dropped; plain heap creation and queries.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                made: Mutex::default(),
            })
        }
    }

    fn pipeline(&self, device: &ID3D12Device, format: DXGI_FORMAT) -> Option<ID3D12PipelineState> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, p)) = made.iter().find(|m| m.0 == format.0) {
            return p.clone();
        }
        let p = match self.make(device, format) {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::warn!(error = %e, format = format.0, "frame generation: no pipeline to keep the player with");
                None
            }
        };
        made.push((format.0, p.clone()));
        p
    }

    fn make(&self, device: &ID3D12Device, format: DXGI_FORMAT) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let vs = crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1"))?;
        let ps = crate::host::compile(SOURCE, s!("kept"), s!("ps_5_1"))?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() };
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        let mut targets = [DXGI_FORMAT_UNKNOWN; 8];
        targets[0] = format;
        // SAFETY: the description points at live data through the call.
        unsafe {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                VS: code(&vs[..]),
                PS: code(&ps[..]),
                BlendState: blending,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: targets,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            device.CreateGraphicsPipelineState(&desc)
        }
    }
}

/// A view format for a texture of `format` (typeless and depth formats read
/// as their first channel's floats).
fn viewed(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_D32_FLOAT => DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_D16_UNORM => DXGI_FORMAT_R16_UNORM,
        DXGI_FORMAT_R16G16_TYPELESS => DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R32G32_TYPELESS => DXGI_FORMAT_R32G32_FLOAT,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R32G32B32A32_TYPELESS => DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_TYPELESS => DXGI_FORMAT_B8G8R8A8_UNORM,
        other => other,
    }
}

fn texture(device: &ID3D12Device, like: &D3D12_RESOURCE_DESC, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> Option<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: like.Width,
        Height: like.Height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: like.Format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain object creation.
    match unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) } {
        Ok(()) => made,
        Err(e) => {
            tracing::warn!(error = %e, "frame generation: no texture to keep the player in");
            None
        }
    }
}

/// Our textures for a window picture like `back`, made again on a change of
/// size or format.
fn textures(device: &ID3D12Device, back: &ID3D12Resource) -> Option<(ID3D12Resource, ID3D12Resource)> {
    // SAFETY: a plain query.
    let desc = unsafe { back.GetDesc() };
    let key = (desc.Width, desc.Height, desc.Format.0);
    let mut held = TEXTURES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = held.as_ref().filter(|t| t.made_for == key) {
        return Some((t.picture.clone(), t.layer.clone()));
    }
    let picture = texture(device, &desc, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST)?;
    let layer = texture(device, &desc, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)?;
    // (A layer replaced while Streamline may still read the old one: only on
    // a change of the window's size or format, after the swap chain's
    // buffers were made again, when nothing of the frames before runs.)
    *held = Some(Textures { picture: picture.clone(), layer: layer.clone(), made_for: key });
    Some((picture, layer))
}

/// Records on `list`, after the window's picture was drawn into `back` (in
/// the present state, which it is left in): the layer of what generated
/// frames keep from this real frame. `ui`: the interface plane, if the
/// title gives one, and how it is viewed; readable by pixel shaders.
pub(crate) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    ui: Option<(&ID3D12Resource, DXGI_FORMAT)>,
) {
    DRAWN.store(false, Ordering::Release);
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    let Some(inputs) = crate::dlssfg::mask_inputs() else { return };
    let Some(pass) = pass(&host.device) else { return };
    let Some((picture, layer)) = textures(&host.device, back) else { return };
    // SAFETY: plain queries.
    let (back_desc, depth_desc, vectors_desc) = unsafe { (back.GetDesc(), inputs.depth.GetDesc(), inputs.vectors.GetDesc()) };
    let format = viewed(back_desc.Format);
    let Some(pipeline) = pass.pipeline(&host.device, format) else { return };
    let size = [back_desc.Width as f32, back_desc.Height as f32];
    let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
    // The vectors' units to their own pixels, then to the window's.
    let to_window = [0, 1].map(|i| scale(inputs.vectors_scale[i]) * size[i] / inputs.vectors_size[i].max(1) as f32);
    let (near, far) = (inputs.planes[0].min(inputs.planes[1]), inputs.planes[0].max(inputs.planes[1]));
    if !(near > 0.0 && far > near) {
        return;
    }
    let flags = u32::from(inputs.depth_inverted)
        | if ui.is_some() { 2 } else { 0 }
        | if matches!(mode, Mode::Show | Mode::Test) { 4 } else { 0 }
        | if mode == Mode::Test { 8 } else { 0 };
    {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!(
                depth = depth_desc.Format.0,
                depth_viewed = viewed(depth_desc.Format).0,
                vectors = vectors_desc.Format.0,
                vectors_viewed = viewed(vectors_desc.Format).0,
                window = back_desc.Format.0,
                render = ?inputs.render,
                vectors_size = ?inputs.vectors_size,
                to_window = ?to_window,
                near,
                far,
                depth_inverted = inputs.depth_inverted,
                interface_plane = ui.is_some(),
                "frame generation: keeping the player: first layer drawn"
            );
        }
    }
    let constants: [u32; CONSTANTS] = [
        size[0].to_bits(),
        size[1].to_bits(),
        (inputs.render[0] as f32).to_bits(),
        (inputs.render[1] as f32).to_bits(),
        (inputs.vectors_size[0] as f32).to_bits(),
        (inputs.vectors_size[1] as f32).to_bits(),
        to_window[0].to_bits(),
        to_window[1].to_bits(),
        near.to_bits(),
        far.to_bits(),
        NEAR_M.to_bits(),
        SLOW_PX.to_bits(),
        flags,
        REACH_PX.to_bits(),
        0,
    ];
    let slot = (pass.next.fetch_add(1, Ordering::Relaxed) % (VIEWS / EACH)) * EACH;
    let cpu = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + i) * pass.step) as usize };
    let gpu = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) };
    let view = |format: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let t = crate::host::transition;
    let read = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    let rest = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    // SAFETY: an open list of ours; `back` in the present state; our
    // textures and the input copies in their states of rest; live views.
    unsafe {
        list.ResourceBarrier(&[t(back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        list.CopyResource(&picture, back);
        list.ResourceBarrier(&[
            t(back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT),
            t(&picture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE),
            t(&inputs.depth, rest, read),
            t(&inputs.vectors, rest, read),
            t(&layer, rest, D3D12_RESOURCE_STATE_RENDER_TARGET),
        ]);
        host.device.CreateShaderResourceView(&picture, Some(&view(format)), cpu(0));
        host.device.CreateShaderResourceView(&inputs.depth, Some(&view(viewed(depth_desc.Format))), cpu(1));
        host.device.CreateShaderResourceView(&inputs.vectors, Some(&view(viewed(vectors_desc.Format))), cpu(2));
        match ui {
            Some((plane, as_format)) => host.device.CreateShaderResourceView(plane, Some(&view(as_format)), cpu(3)),
            None => host.device.CreateShaderResourceView(None, Some(&view(DXGI_FORMAT_R8G8B8A8_UNORM)), cpu(3)),
        }
        let target = host.rtv(0, Some(&layer), None);
        list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        list.SetGraphicsRootSignature(&pass.root);
        list.SetPipelineState(&pipeline);
        list.SetGraphicsRootDescriptorTable(0, gpu);
        list.SetGraphicsRoot32BitConstants(1, CONSTANTS as u32, constants.as_ptr().cast(), 0);
        list.OMSetRenderTargets(1, Some(&target), false, None);
        list.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: size[0],
            Height: size[1],
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: size[0] as i32, bottom: size[1] as i32 }]);
        list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        list.DrawInstanced(3, 1, 0, 0);
        list.ResourceBarrier(&[
            t(&picture, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
            t(&inputs.depth, read, rest),
            t(&inputs.vectors, read, rest),
            t(&layer, D3D12_RESOURCE_STATE_RENDER_TARGET, rest),
        ]);
    }
    DRAWN.store(true, Ordering::Release);
}

/// The layer drawn for the present about to be made, once (Streamline's
/// tag for it), with its size.
pub(crate) fn take_layer() -> Option<(ID3D12Resource, [u32; 2])> {
    if !DRAWN.swap(false, Ordering::AcqRel) {
        return None;
    }
    let held = TEXTURES.lock().unwrap_or_else(|e| e.into_inner());
    held.as_ref().map(|t| (t.layer.clone(), [t.made_for.0 as u32, t.made_for.1]))
}
