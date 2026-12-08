use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32_UINT, DXGI_FORMAT_UNKNOWN};
use windows::core::s;

use crate::hud_layout::{Frame, HudState};

pub(super) const SOURCE: &str = include_str!("hud_plane.hlsl");
/// Local change (HDR): the cuts' views come after the plane pass's own three
/// (plane, HDR gain, motion vectors): the cuts as read at `t3`, then as
/// written by the compute pass.
pub(super) const CUTS: u32 = 3;
pub(super) const DESCRIPTORS: u32 = CUTS + 2;

const COMPUTE_RANGES: [D3D12_DESCRIPTOR_RANGE; 2] = [
    D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
        NumDescriptors: 1,
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: 0,
    },
    D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
        NumDescriptors: 1,
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: CUTS + 1,
    },
];

pub(super) const CONSTANTS: D3D12_ROOT_PARAMETER = D3D12_ROOT_PARAMETER {
    ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
    Anonymous: D3D12_ROOT_PARAMETER_0 {
        Constants: D3D12_ROOT_CONSTANTS {
            ShaderRegister: 1,
            RegisterSpace: 0,
            Num32BitValues: 3,
        },
    },
    ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Layout {
    Fit([f32; 2]),
    CenterHud([f32; 2]),
}

impl Layout {
    pub(super) fn for_plane(
        source: (u64, u32),
        output: [u32; 2],
        overlay: bool,
        ui: Frame,
    ) -> Option<Self> {
        let canvas = ui.canvas?;
        let shape = (u64::from(canvas.0), canvas.1);
        placement(ui.state, ui.centered, source, output, shape, overlay)
    }

    fn constants(self) -> [u32; 3] {
        let ([left, right], mode) = match self {
            Self::Fit(band) => (band, 1),
            Self::CenterHud(band) => (band, 2),
        };
        [left.to_bits(), right.to_bits(), mode]
    }
}

fn placement(
    state: HudState,
    centered: bool,
    source: (u64, u32),
    output: [u32; 2],
    canvas: (u64, u32),
    overlay: bool,
) -> Option<Layout> {
    let [w, h] = output.map(u64::from);
    if h == 0 || w * 9 <= h * 16 {
        return None;
    }
    let band_width = (h * 16 + 4) / 9;
    let left = (w - band_width) / 2;
    let band = [
        left as f32 / w as f32,
        (left + band_width) as f32 / w as f32,
    ];
    let legacy = source.0 * 9 == u64::from(source.1) * 16;
    match (state, overlay) {
        (HudState::Startup | HudState::Video, true) if legacy || source == canvas => {
            Some(Layout::Fit(band))
        }
        (HudState::Startup, false) if legacy => Some(Layout::Fit(band)),
        (HudState::Video, false) if legacy || source == canvas || source == (w, h as u32) => {
            Some(Layout::Fit(band))
        }
        (HudState::Gameplay | HudState::Pause, true)
            if source == canvas && centered =>
        {
            Some(Layout::CenterHud(band))
        }
        _ => None,
    }
}

pub(super) struct Split {
    pub(super) compute_root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    cuts: ID3D12Resource,
}

impl Split {
    pub(super) fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        let cs = crate::host::compile(crate::planes::shader_source(), s!("find_splits"), s!("cs_5_1"))?;
        let table = D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: COMPUTE_RANGES.len() as u32,
                    pDescriptorRanges: COMPUTE_RANGES.as_ptr(),
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let compute_root = crate::host::root_signature_from_params(device, &[table, CONSTANTS])?;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            CreationNodeMask: 1,
            VisibleNodeMask: 1,
            ..Default::default()
        };
        let resource = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 12,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        // SAFETY: the descriptions and compute shader bytecode outlive their calls.
        unsafe {
            let pipeline =
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&compute_root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: cs.as_ptr().cast(),
                        BytecodeLength: cs.len(),
                    },
                    ..Default::default()
                })?;
            let mut cuts: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &resource,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut cuts,
            )?;
            let cuts = cuts.ok_or_else(windows::core::Error::empty)?;
            crate::hostmem::committed(crate::hostmem::Pool::HudLayers, &heap, &cuts);
            crate::residency::set_resource(device, &cuts, crate::residency::Priority::Elevated);
            Ok(Self {
                compute_root,
                pipeline,
                cuts,
            })
        }
    }

    pub(super) unsafe fn bind(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        root: &ID3D12RootSignature,
        cpu: usize,
        step: usize,
        gpu: D3D12_GPU_DESCRIPTOR_HANDLE,
        layout: Layout,
    ) {
        let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV {
                    NumElements: 3,
                    ..Default::default()
                },
            },
        };
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV {
                    NumElements: 3,
                    ..Default::default()
                },
            },
        };
        let constants = layout.constants();
        let center = matches!(layout, Layout::CenterHud(_));
        // SAFETY: this draw owns the descriptor slot, and present lists share the graphics queue.
        unsafe {
            device.CreateShaderResourceView(
                center.then_some(&self.cuts),
                Some(&srv),
                D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + CUTS as usize * step },
            );
            if center {
                device.CreateUnorderedAccessView(
                    &self.cuts,
                    None,
                    Some(&uav),
                    D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: cpu + (CUTS as usize + 1) * step,
                    },
                );
                list.ResourceBarrier(&[crate::host::transition(
                    &self.cuts,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                )]);
                list.SetComputeRootSignature(&self.compute_root);
                list.SetComputeRootDescriptorTable(0, gpu);
                list.SetComputeRoot32BitConstants(1, 3, constants.as_ptr().cast(), 0);
                list.SetPipelineState(&self.pipeline);
                list.Dispatch(1, 1, 1);
                list.ResourceBarrier(&[crate::host::transition(
                    &self.cuts,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                )]);
            }
            list.SetGraphicsRootSignature(root);
            list.SetGraphicsRoot32BitConstants(2, 3, constants.as_ptr().cast(), 0);
        }
    }

    pub(super) unsafe fn unbind(&self, list: &ID3D12GraphicsCommandList) {
        // SAFETY: the draw that read the cuts precedes the transition.
        unsafe {
            list.ResourceBarrier(&[crate::host::transition(
                &self.cuts,
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            )]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_hud_preserves_the_pause_maps_full_width_marker_plane() {
        let output = [5120, 1440];
        let canvas = (7680, 2160);
        let source = (u64::from(canvas.0), canvas.1);
        let mut frame = Frame { state: HudState::Pause, canvas: Some(canvas), centered: true };
        assert_eq!(Layout::for_plane(source, output, true, frame), Some(Layout::CenterHud([0.25, 0.75])));
        frame.state = HudState::Map;
        assert_eq!(Layout::for_plane(source, output, true, frame), None);
    }

    #[test]
    fn native_hud_uses_a_center_band_without_resizing_the_pause_map() {
        let canvas = (7680, 2160);
        let output = [5120, 1440];
        let band = [0.25, 0.75];
        assert_eq!(
            placement(
                HudState::Gameplay,
                true,
                canvas,
                output,
                canvas,
                true
            ),
            Some(Layout::CenterHud(band))
        );
        assert_eq!(
            placement(
                HudState::Pause,
                false,
                canvas,
                output,
                canvas,
                true
            ),
            None
        );
        assert_eq!(
            placement(
                HudState::Startup,
                false,
                canvas,
                output,
                canvas,
                true
            ),
            Some(Layout::Fit(band))
        );
        assert_eq!(
            placement(
                HudState::Loading,
                false,
                canvas,
                output,
                canvas,
                true
            ),
            None
        );
        assert_eq!(
            placement(
                HudState::Video,
                false,
                (1920, 1080),
                output,
                canvas,
                false
            ),
            Some(Layout::Fit(band))
        );
    }

    #[test]
    fn native_hud_shaders_compile_for_the_present_pipeline() {
        for (entry, model) in [
            (s!("corner"), s!("vs_5_1")),
            (s!("texel_hud"), s!("ps_5_1")),
            (s!("find_splits"), s!("cs_5_1")),
        ] {
            crate::host::compile(crate::planes::shader_source(), entry, model).unwrap();
        }
    }
}
