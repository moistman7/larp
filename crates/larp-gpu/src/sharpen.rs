//! Sharpening of the upscaled picture, one strength for whichever upscaler
//! answers the title's (the layer's settings, [`ask`]): FSR sharpens with
//! its own RCAS, given the strength in its dispatch (`crate::fsr`); DLSS
//! has no sharpening of its own, so a compute pass of ours runs on DLSS's
//! picture, in the title's list where the dispatch stands, with the filter
//! asked ([`ask_mode`]): AMD FidelityFX RCAS (the default), AMD FidelityFX
//! CAS, or NVIDIA Image Scaling's sharpen-only mode (the one before; kept
//! to compare). With the title's own upscaler nothing is sharpened.
//!
//! The title sharpens neither: its FidelityFX dispatch asks for none (the
//! FSR object's sharpness, 0 from its constructor), and its own sharpening
//! pass runs only below upscaler mode 2, so never with TAA2 (6) or
//! FidelityFX (7). Off
//! by default, as on the console.
//!
//! # No copy ([`prepare_dlss_target`], [`record`])
//!
//! When a pass is to run, DLSS writes not the title's output but a texture
//! of ours made for its size and format ([`prepare_dlss_target`]); the pass
//! reads that and writes the title's output, so the output is written once
//! and never copied (VODKA 0.4.3; NIS here first copied DLSS's output out
//! and sharpened it back). Our texture rests in the unordered access layout
//! DLSS writes it in and is taken to a shader read around the pass; the
//! output stands in the unordered access layout the title hands it in
//! (`crate::dlss` `output`). Root signature, pipelines and the
//! shader-visible heap of the two views are ours; the title's next draw or
//! dispatch sets its own again (`crate::draw::State::after_foreign`, as
//! after NGX).
//!
//! # HDR
//!
//! The mode follows the context's FFX_HDR. With it the upscaler's output is
//! linear and scene-referred (the title's tone mapping comes after it).
//! RCAS and CAS take each tap through a hue-preserving Reinhard curve
//! (`sqrt(m / (1 + m))` of the largest channel, VODKA 0.4.3) into [0, 1),
//! where their contrast limits hold, and back, the result's peak bounded
//! by the neighbourhood's (a quarter above it), so bright edges get no dark
//! halo and highlights no spikes for the bloom to blow up. NIS takes its
//! linear HDR mode: it sharpens the square root of the luminance and scales
//! the colour by the change, never below 0, with no clamp. Without FFX_HDR
//! the input is in [0, 1], as FSR takes it, and so is the output.
//!
//! NIS's sources: NVIDIA Image Scaling SDK 1.0.3, MIT (`nis/LICENSE.txt`),
//! unchanged, `NVSharpen` with the options NVIDIA's `NISOptimizer` gives
//! sharpening alone on its own cards. RCAS and CAS: written after AMD
//! FidelityFX's (MIT) by VODKA (GPL-3.0-or-later). All compiled by
//! `D3DCompile` at their first pass (`crate::host::compile`, cs_5_1).
//!
//! A failure (the compiler, the host's objects, a format the host cannot
//! load, sample or store) is said once and gives the pass up for the run:
//! DLSS then writes the output as before, and the picture stays as it made
//! it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::barriers::{ACCESS_SHADER_RESOURCE, LAYOUT_UNORDERED_ACCESS};
use crate::host::HostList;

/// Which filter sharpens DLSS's picture ([`ask_mode`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    /// AMD FidelityFX RCAS: a cross of 5 taps, its lobe bounded so it
    /// cannot ring, and damped on lone-pixel noise (ray tracing's, DLSS's).
    Rcas = 0,
    /// AMD FidelityFX CAS: 3x3 taps, contrast-adaptive.
    Cas = 1,
    /// NVIDIA Image Scaling, sharpen only.
    Nis = 2,
}

impl Mode {
    fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Cas,
            2 => Self::Nis,
            _ => Self::Rcas,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rcas => "AMD RCAS",
            Self::Cas => "AMD CAS",
            Self::Nis => "NVIDIA Image Scaling",
        }
    }

    /// Its pipelines' place: one for SDR, one for linear HDR.
    fn index(self, hdr: bool) -> usize {
        (self as usize) * 2 + usize::from(hdr)
    }
}

/// The strength asked for, 0 (off) to 1, as an `f32`'s bits.
static ASKED: AtomicU32 = AtomicU32::new(0);

/// The filter asked for, a [`Mode`].
static MODE: AtomicU32 = AtomicU32::new(Mode::Rcas as u32);

/// Asks for a strength, 0 (off) to 1; taken at the next dispatch.
pub fn ask(strength: f64) {
    let s = if strength.is_finite() { strength.clamp(0.0, 1.0) as f32 } else { 0.0 };
    ASKED.store(s.to_bits(), Relaxed);
}

/// The strength asked for, 0 (off) to 1.
pub fn strength() -> f32 {
    f32::from_bits(ASKED.load(Relaxed))
}

/// Asks for a filter (0 RCAS, 1 CAS, 2 NIS; else RCAS); taken at the next
/// dispatch.
pub fn ask_mode(mode: u32) {
    MODE.store(Mode::from_u32(mode) as u32, Relaxed);
}

/// The filter asked for.
pub fn mode() -> Mode {
    Mode::from_u32(MODE.load(Relaxed))
}

const NIS_MAIN: &str = include_str!("nis/NIS_Main.hlsl");
const NIS_SCALER: &str = include_str!("nis/NIS_Scaler.h");

/// `NISOptimizer` (`NIS_Config.h`) for sharpening alone on NVIDIA's cards:
/// 32 by 32 pixels to a group of 128 threads.
const BLOCK: u32 = 32;
const THREADS: u32 = 128;

/// RCAS's and CAS's groups: 8 by 8 pixels.
const GROUP: u32 = 8;

/// Views in our heap, used as a ring: a pass writes two (our texture's
/// shader view, the output's unordered access view), which last until its
/// list has run.
const VIEWS: u32 = 64;

/// The first subresource, as a barrier's range.
const FIRST: [u32; 6] = [0; 6];

/// Why the pass was given up for the run.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
/// The frame of the last DLSS evaluation ([`prepare_dlss_target`]; 0: none
/// yet) and whether it was HDR.
static LAST_DLSS: AtomicU64 = AtomicU64::new(0);
static HDR: AtomicBool = AtomicBool::new(false);
/// Passes recorded since the last report; our textures made since the
/// start.
static PASSES: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("sharpening: given up for the run; DLSS's picture is not sharpened: {why}");
    }
}

/// `NISConfig` (`NIS_Config.h`), the shader's constants in their order
/// (read by the shader alone, from the bytes).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct Config {
    detect_ratio: f32,
    detect_thres: f32,
    min_contrast_ratio: f32,
    ratio_norm: f32,
    contrast_boost: f32,
    eps: f32,
    sharp_start_y: f32,
    sharp_scale_y: f32,
    sharp_strength_min: f32,
    sharp_strength_scale: f32,
    sharp_limit_min: f32,
    sharp_limit_scale: f32,
    scale: [f32; 2],
    dst_norm: [f32; 2],
    src_norm: [f32; 2],
    input_viewport: [u32; 4],
    output_viewport: [u32; 4],
    reserved: [f32; 2],
}

/// The constants' 32-bit values: NIS's [`Config`], RCAS's and CAS's
/// [`Params`] in the first of the same root constants.
const CONSTANTS: u32 = (size_of::<Config>() / 4) as u32;
const _: () = assert!(CONSTANTS == 28);

/// RCAS's and CAS's constants.
#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    width: u32,
    height: u32,
    strength: f32,
    _pad: u32,
}
const _: () = assert!(size_of::<Params>() <= size_of::<Config>());

/// `NVSharpenUpdateConfig` (`NIS_Config.h`) for the whole of a `width` x
/// `height` texture, sharpness `sharpness`, linear HDR (`hdr`) or SDR.
fn config(sharpness: f32, width: u32, height: u32, hdr: bool) -> Config {
    let slider = sharpness.clamp(0.0, 1.0) - 0.5;
    // Different scales below and above the middle: 0 sharpens nothing, 1
    // not too much.
    let (max_scale, min_scale, limit_scale) = if slider >= 0.0 { (1.25, 1.25, 1.25) } else { (1.75, 1.0, 1.0) };
    let (detect_thres, min_contrast, max_contrast, start_y, end_y) =
        if hdr { (32.0 / 1024.0, 1.5, 5.0, 0.3, 0.5) } else { (64.0 / 1024.0, 2.0, 10.0, 0.45, 0.9) };
    let (strength_min, strength_max, limit_min, limit_max) = if hdr {
        (
            (0.4 + slider * min_scale * 1.1f32).max(0.0),
            2.2 + slider * max_scale * 1.8,
            (0.10 + slider * limit_scale * 0.28f32).max(0.06),
            0.6 + slider * limit_scale * 0.6,
        )
    } else {
        (
            (0.4 + slider * min_scale * 1.2f32).max(0.0),
            1.6 + slider * max_scale * 1.8,
            (0.14 + slider * limit_scale * 0.32f32).max(0.1),
            0.5 + slider * limit_scale * 0.6,
        )
    };
    let norm = [1.0 / width as f32, 1.0 / height as f32];
    Config {
        detect_ratio: 2.0 * 1127.0 / 1024.0,
        detect_thres,
        min_contrast_ratio: min_contrast,
        ratio_norm: 1.0 / (max_contrast - min_contrast),
        contrast_boost: 1.0,
        eps: 1.0 / 255.0,
        sharp_start_y: start_y,
        sharp_scale_y: 1.0 / (end_y - start_y),
        sharp_strength_min: strength_min,
        sharp_strength_scale: strength_max - strength_min,
        sharp_limit_min: limit_min,
        sharp_limit_scale: limit_max - limit_min,
        scale: [1.0, 1.0],
        dst_norm: norm,
        src_norm: norm,
        input_viewport: [0, 0, width, height],
        output_viewport: [0, 0, width, height],
        reserved: [0.0; 2],
    }
}

/// RCAS and CAS (VODKA 0.4.3, `crates/larp-gpu/src/sharpen.rs`), one
/// source: `SHARPEN_CAS` picks the filter, `SHARPEN_HDR` the space.
const AMD_BODY: &str = r#"
cbuffer Params : register(b0) {
    uint g_width;
    uint g_height;
    float g_strength;
    uint g_pad;
};

Texture2D<float4> g_src : register(t0);
RWTexture2D<float4> g_dst : register(u0);

float3 sanitize(float3 c) {
    return float3(
        (c.r > 0.0) ? min(c.r, 65000.0) : 0.0,
        (c.g > 0.0) ? min(c.g, 65000.0) : 0.0,
        (c.b > 0.0) ? min(c.b, 65000.0) : 0.0
    );
}

float4 load_clamped(int2 p) {
    int2 q = clamp(p, int2(0, 0), int2((int)g_width - 1, (int)g_height - 1));
    return g_src.Load(int3(q, 0));
}

float3 to_work(float3 c) {
    c = sanitize(c);
#if SHARPEN_HDR
    // Hue-preserving Reinhard of the largest channel: linear [0, inf) to
    // [0, 1), about gamma 2 in the shadows, rolling off the highlights.
    float m = max(c.r, max(c.g, c.b));
    float tm = sqrt(m / (1.0 + m));
    return (m > 1e-6) ? c * (tm / m) : float3(0.0, 0.0, 0.0);
#else
    return saturate(c);
#endif
}

float3 from_work(float3 t, float max_linear) {
#if SHARPEN_HDR
    t = max(t, 0.0);
    float tm = max(t.r, max(t.g, t.b));
    if (tm <= 1e-6) {
        return float3(0.0, 0.0, 0.0);
    }
    float u = min(tm, 0.9999);
    float u2 = u * u;
    float m = u2 / max(1.0 - u2, 1e-4);
    // No peak far above the neighbourhood's, near the curve's asymptote.
    m = min(m, max_linear * 1.25 + 0.25);
    return t * (m / tm);
#else
    return saturate(t);
#endif
}

float fast_luma(float3 c) {
    return 0.25 * c.r + 0.5 * c.g + 0.25 * c.b;
}

float max3(float3 v) {
    return max(v.r, max(v.g, v.b));
}

[numthreads(8, 8, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= g_width || tid.y >= g_height) {
        return;
    }
    int2 pos = int2(tid.xy);
    float4 center = load_clamped(pos);
    float3 b_lin = sanitize(load_clamped(pos + int2( 0, -1)).rgb);
    float3 d_lin = sanitize(load_clamped(pos + int2(-1,  0)).rgb);
    float3 e_lin = sanitize(center.rgb);
    float3 f_lin = sanitize(load_clamped(pos + int2( 1,  0)).rgb);
    float3 h_lin = sanitize(load_clamped(pos + int2( 0,  1)).rgb);

    float3 b = to_work(b_lin);
    float3 d = to_work(d_lin);
    float3 e = to_work(e_lin);
    float3 f = to_work(f_lin);
    float3 h = to_work(h_lin);

    float max_lin = max(max(max(max3(b_lin), max3(d_lin)), max(max3(f_lin), max3(h_lin))), max3(e_lin));
    float s = saturate(g_strength);

#if SHARPEN_CAS
    float3 a_lin = sanitize(load_clamped(pos + int2(-1, -1)).rgb);
    float3 c_lin = sanitize(load_clamped(pos + int2( 1, -1)).rgb);
    float3 g_lin = sanitize(load_clamped(pos + int2(-1,  1)).rgb);
    float3 i_lin = sanitize(load_clamped(pos + int2( 1,  1)).rgb);
    float3 a = to_work(a_lin);
    float3 c = to_work(c_lin);
    float3 g = to_work(g_lin);
    float3 i = to_work(i_lin);
    max_lin = max(max_lin, max(max(max3(a_lin), max3(c_lin)), max(max3(g_lin), max3(i_lin))));

    float3 mnRGB = min(min(min(d, e), min(f, b)), h);
    float3 mnRGB2 = min(mnRGB, min(min(a, c), min(g, i)));
    mnRGB += mnRGB2;

    float3 mxRGB = max(max(max(d, e), max(f, b)), h);
    float3 mxRGB2 = max(mxRGB, max(max(a, c), max(g, i)));
    mxRGB += mxRGB2;

    float3 rcpMRGB = rcp(max(mxRGB, 1e-5));
    float3 ampRGB = sqrt(saturate(min(mnRGB, 2.0 - mxRGB) * rcpMRGB));

    // 0 (off) to 1 (CAS's peak, -1/5), linearly.
    float3 wRGB = ampRGB * (-0.2 * s);
    float3 rcpWeightRGB = rcp(1.0 + 4.0 * wRGB);
    float3 outRGB = (b * wRGB + d * wRGB + f * wRGB + h * wRGB + e) * rcpWeightRGB;
#else
    float bL = fast_luma(b);
    float dL = fast_luma(d);
    float eL = fast_luma(e);
    float fL = fast_luma(f);
    float hL = fast_luma(h);

    // Lone-pixel noise: less sharpening.
    float nz = 0.25 * (bL + dL + fL + hL) - eL;
    float maxL = max(max(max(bL, dL), max(fL, hL)), eL);
    float minL = min(min(min(bL, dL), min(fL, hL)), eL);
    nz = saturate(abs(nz) * rcp(max(maxL - minL, 1e-5)));
    nz = -0.5 * nz + 1.0;

    float3 mn4 = min(min(b, d), min(f, h));
    float3 mx4 = max(max(b, d), max(f, h));

    float3 hitMin = min(mn4, e) * rcp(max(4.0 * mx4, 1e-5));
    float3 hitMax = (1.0 - max(mx4, e)) * rcp(min(4.0 * mn4 - 4.0, -1e-5));
    float3 lobeRGB = max(-hitMin, hitMax);

    // RCAS's limit: 0.25 - 1/16.
    float lobe = max(-0.1875, min(max3(lobeRGB), 0.0)) * s * nz;
    float3 outRGB = (lobe * (b + d + f + h) + e) * rcp(4.0 * lobe + 1.0);
#endif

    g_dst[pos] = float4(from_work(outRGB, max_lin), center.a);
}
"#;

/// The shader's source for `mode` in linear HDR (`hdr`) or SDR. NIS: its
/// options ahead of its main file, its header in the place the main file
/// includes it.
fn source(mode: Mode, hdr: bool) -> String {
    if mode != Mode::Nis {
        return format!("#define SHARPEN_HDR {}\n#define SHARPEN_CAS {}\n{AMD_BODY}", u8::from(hdr), u8::from(mode == Mode::Cas));
    }
    let options = format!(
        "#define NIS_SCALER 0\n#define NIS_HDR_MODE {}\n#define NIS_CLAMP_OUTPUT {}\n#define NIS_BLOCK_WIDTH {BLOCK}\n\
         #define NIS_BLOCK_HEIGHT {BLOCK}\n#define NIS_THREAD_GROUP_SIZE {THREADS}\n",
        u8::from(hdr),
        u8::from(!hdr)
    );
    options + &NIS_MAIN.replacen("#include \"NIS_Scaler.h\"", NIS_SCALER, 1)
}

/// What the pass records with: the heap of its views, the root signature,
/// a pipeline for each filter and space (SDR, linear HDR; made at its first
/// pass, None if it could not be), and our texture.
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pipelines: [OnceLock<Option<ID3D12PipelineState>>; 6],
    copy: Mutex<Option<ID3D12Resource>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| Pass::new(device).map_err(|e| give_up(format!("its heap or root signature ({e})"))).ok())
        .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = |kind, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        // t0, then u0.
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1)];
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        // s0: NIS's `samplerLinearClamp` (RCAS and CAS load).
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameters, ranges and
        // sampler; the blob's bytes are used before it is dropped; plain
        // heap creation and queries.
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
                pipelines: Default::default(),
                copy: Mutex::new(None),
            })
        }
    }

    /// The pipeline of `mode` in linear HDR (`hdr`) or SDR.
    fn pipeline(&self, device: &ID3D12Device, mode: Mode, hdr: bool) -> Option<&ID3D12PipelineState> {
        self.pipelines[mode.index(hdr)]
            .get_or_init(|| {
                let made = self.make(device, mode, hdr);
                made.map_err(|e| give_up(format!("the {} pipeline, HDR {hdr} ({e})", mode.label()))).ok()
            })
            .as_ref()
    }

    fn make(&self, device: &ID3D12Device, mode: Mode, hdr: bool) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let code = crate::host::compile(&source(mode, hdr), s!("main"), s!("cs_5_1"))?;
        // SAFETY: the description points at the live code and root
        // signature through the call.
        unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })
        }
    }

    /// Our texture for an output of `desc`: the one there is if it has the
    /// output's size and format, else a new one in the unordered access
    /// layout, for DLSS to write.
    fn copy(&self, device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC, mode: Mode, hdr: bool) -> Option<ID3D12Resource> {
        let mut copy = self.copy.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = copy.as_ref() {
            // SAFETY: a live resource.
            let d = unsafe { c.GetDesc() };
            if (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, desc.Format) {
                return Some(c.clone());
            }
        }
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 {
            give_up(format!("the output is no plain 2D texture ({desc:?})"));
            return None;
        }
        if !usable(device, desc.Format) {
            give_up(format!("the output's format {} cannot be loaded, sampled and stored by shaders on this host", desc.Format.0));
            return None;
        }
        let made_desc = D3D12_RESOURCE_DESC {
            MipLevels: 1,
            Alignment: 0,
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..*desc
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture; the unordered access state is
        // the unordered access layout.
        let result = unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &made_desc,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                None,
                &mut made,
            )
        };
        let made = match (result, made) {
            (Ok(()), Some(t)) => t,
            (result, _) => {
                give_up(format!("a texture for DLSS's picture ({}x{}, format {}: {result:?})", desc.Width, desc.Height, desc.Format.0));
                return None;
            }
        };
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
        MADE.fetch_add(1, Relaxed);
        tracing::info!(
            size = format_args!("{}x{}", desc.Width, desc.Height),
            format = desc.Format.0,
            filter = mode.label(),
            space = if hdr { "linear HDR" } else { "SDR" },
            strength = strength(),
            "sharpening: on DLSS's picture; a texture made for DLSS to write, of the output's size and format"
        );
        *copy = Some(made.clone());
        Some(made)
    }
}

/// Whether shaders on the host can load and sample `format` and store to it
/// through a typed unordered access view.
fn usable(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32)
    };
    asked.is_ok()
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_SHADER_LOAD.0 != 0
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE.0 != 0
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW.0 != 0
        && support.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0 != 0
}

/// DLSS is about to be evaluated into `output` (the host texture of the
/// title's output) in linear HDR (`hdr`, the context's FFX_HDR) or not:
/// where a strength is asked and the pass can run, our texture for DLSS to
/// write instead, with the strength and filter the pass is to run with
/// ([`record`]). `None`: DLSS writes the output, unsharpened.
pub(crate) fn prepare_dlss_target(output: *mut c_void, hdr: bool) -> Option<(ID3D12Resource, f32, Mode)> {
    LAST_DLSS.store(crate::frame::current().max(1), Relaxed);
    HDR.store(hdr, Relaxed);
    let strength = strength();
    if strength <= 0.0 || GIVEN_UP.get().is_some() {
        return None;
    }
    let mode = mode();
    // SAFETY: the host texture of the title's output, alive while the
    // title's resource is, through this call.
    let output = unsafe { ID3D12Resource::from_raw_borrowed(&output) }?;
    let host = crate::host::host()?;
    let pass = pass(&host.device)?;
    // Made now, so that a pipeline that cannot be leaves DLSS the output.
    pass.pipeline(&host.device, mode, hdr)?;
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    pass.copy(&host.device, &desc, mode, hdr).map(|src| (src, strength, mode))
}

/// DLSS's evaluation into `src` (from [`prepare_dlss_target`]) was recorded
/// into `list`: the pass is recorded behind it, reading `src` and writing
/// `output`, and the title's state is set again by its next draw or
/// dispatch.
pub(crate) fn record(
    list: &HostList,
    state: &mut crate::draw::State,
    src: &ID3D12Resource,
    output: *mut c_void,
    hdr: bool,
    strength: f32,
    mode: Mode,
) {
    // SAFETY: the host texture of the title's output, alive while the
    // title's resource is, through this call.
    let Some(output) = (unsafe { ID3D12Resource::from_raw_borrowed(&output) }) else { return };
    let Some(host) = crate::host::host() else { return };
    let Some(pass) = pass(&host.device) else { return };
    let Some(pipeline) = pass.pipeline(&host.device, mode, hdr) else { return };
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    let (width, height) = (desc.Width as u32, desc.Height);
    let mut constants = [0u32; CONSTANTS as usize];
    let groups = if mode == Mode::Nis {
        let config = config(strength, width, height, hdr);
        // SAFETY: both of 28 32-bit values, plain data.
        constants = unsafe { std::mem::transmute::<Config, [u32; CONSTANTS as usize]>(config) };
        [width.div_ceil(BLOCK), height.div_ceil(BLOCK)]
    } else {
        let params = Params { width, height, strength, _pad: 0 };
        constants[..4].copy_from_slice(&[params.width, params.height, params.strength.to_bits(), params._pad]);
        [width.div_ceil(GROUP), height.div_ceil(GROUP)]
    };
    let slot = pass.next.fetch_add(1, Relaxed) % (VIEWS / 2) * 2;
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
    let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    };
    let [src_read, src_back] = crate::barriers::around(src, FIRST, LAYOUT_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE);
    crate::cardzones::own(
        list,
        match mode {
            Mode::Rcas => "layer: RCAS sharpening of DLSS's picture",
            Mode::Cas => "layer: CAS sharpening of DLSS's picture",
            Mode::Nis => "layer: NIS sharpening of DLSS's picture",
        },
    );
    #[cfg(feature = "diagnostics")]
    list.note_op(|| format!("{} sharpening (ours): DLSS's picture, from our texture into the output", mode.label()));
    let l = &list.list;
    // SAFETY: an open list; slots of our heap; the output, live, and our
    // texture, which the list keeps; our heap, root signature and pipeline,
    // live as long as the process; constants of the root signature's count.
    unsafe {
        host.device.CreateShaderResourceView(src, Some(&read), cpu(0));
        crate::shows::wrote(cpu(0), Some(src), "as the sharpener's view of DLSS's picture");
        host.device.CreateUnorderedAccessView(output, None::<&ID3D12Resource>, Some(&write), cpu(1));
        crate::shows::wrote(cpu(1), Some(output), "as the sharpener's view of the upscaled picture");
        crate::barriers::record_textures(l, &[src_read]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(pipeline);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
        l.Dispatch(groups[0], groups[1], 1);
        crate::barriers::record_textures(l, &[src_back]);
    }
    list.keep(src);
    state.after_foreign(list);
    PASSES.fetch_add(1, Relaxed);
}

/// For the settings menu: which sharpener runs, or why none.
pub fn status() -> String {
    use larp_core::i18n::{format, text};
    let filter = mode().label();
    if strength() <= 0.0 {
        return format("status.sharpen_off_filter", &[&filter]);
    }
    if let Some(why) = GIVEN_UP.get() {
        return format("status.sharpen_failed", &[why, &filter]);
    }
    match crate::dlss::upscaler() {
        crate::dlss::DLSS | crate::dlss::DLSS_RR if LAST_DLSS.load(Relaxed) != 0 => {
            let space = if HDR.load(Relaxed) { text("status.sharpen_mode_hdr") } else { "SDR" };
            format("status.sharpen_dlss_mode", &[&filter, &space])
        }
        crate::dlss::DLSS | crate::dlss::DLSS_RR => format("status.sharpen_dlss", &[&filter]),
        crate::dlss::FSR => text("status.sharpen_fsr").to_owned(),
        _ => text("status.sharpen_title_unsupported").to_owned(),
    }
}

/// The report's line (diagnostics builds), once DLSS has evaluated.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if LAST_DLSS.load(Relaxed) == 0 {
        return;
    }
    tracing::debug!(
        "  sharpening ({} on DLSS's picture) per frame: {:.2} passes; strength {:.2}; since the start {} textures \
         made{}",
        mode().label(),
        PASSES.swap(0, Relaxed) as f64 / frames,
        strength(),
        MADE.load(Relaxed),
        GIVEN_UP.get().map_or(String::new(), |why| format!("; given up: {why}")),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_filter_compiles() {
        use windows::core::s;
        for mode in [Mode::Rcas, Mode::Cas, Mode::Nis] {
            for hdr in [false, true] {
                let code = crate::host::compile(&source(mode, hdr), s!("main"), s!("cs_5_1"))
                    .unwrap_or_else(|e| panic!("{} (HDR {hdr}): {e}", mode.label()));
                assert!(code.len() > 64, "{} (HDR {hdr}): {} bytes", mode.label(), code.len());
            }
        }
    }

    #[test]
    fn modes_and_their_pipelines() {
        assert_eq!(Mode::from_u32(0), Mode::Rcas);
        assert_eq!(Mode::from_u32(1), Mode::Cas);
        assert_eq!(Mode::from_u32(2), Mode::Nis);
        assert_eq!(Mode::from_u32(9), Mode::Rcas);
        let places: Vec<usize> =
            [Mode::Rcas, Mode::Cas, Mode::Nis].iter().flat_map(|m| [m.index(false), m.index(true)]).collect();
        assert_eq!(places, [0, 1, 2, 3, 4, 5]);
    }
}
