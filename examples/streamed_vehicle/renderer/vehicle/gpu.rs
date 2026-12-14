//! D3D12 resources owned by the local player. The vehicle BLAS lives in model space.
//! Moving a rigid car transforms the rays, leaving the buffers unchanged.
use super::mesh::Mesh;
use crate::{
    host::{self, HostList},
    hostmem::Pool,
    rt::{buffer, resource_uav_barrier as order},
};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::{
    Win32::Graphics::{Direct3D12::*, Dxgi::Common::*},
    core::Interface,
};

pub struct Pass {
    mesh: ID3D12Resource,
    bottom: Vec<(ID3D12Resource, u32, usize)>,
    scratch: ID3D12Resource,
    last_angles: std::sync::Mutex<Option<[u32; 2]>>,
    top: ID3D12Resource,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    stride: u32,
    next: AtomicU32,
    pub index_start: u32,
    pub vertex_stride: u32,
    pub texture_table: u32,
    pub pivots: [[f32; 3]; 4],
    pub extent: [f32; 3],
    environment: ID3D12Resource,
}
const GROUPS: u32 = 64;
const VIEWS: u32 = 3;
const WORDS: u32 = 56;
pub type Params = [[f32; 4]; 14];

fn upload(b: &[u8]) -> Option<ID3D12Resource> {
    let host = host::host()?;
    let size = b.len() as u64;
    let (r, p) = host
        .card_mapped_buffer(Pool::RayTracing, size)
        .or_else(|| host.upload_buffer(Pool::RayTracing, size))?;
    // SAFETY: newly mapped buffer with exactly the requested capacity.
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len()) };
    Some(r)
}

fn pipeline(
    device: &ID3D12Device,
) -> windows::core::Result<(
    ID3D12RootSignature,
    ID3D12PipelineState,
    ID3D12DescriptorHeap,
    u32,
)> {
    let ranges = [
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 2,
            BaseShaderRegister: 2,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        },
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 2,
        },
    ];
    let table = D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                NumDescriptorRanges: ranges.len() as u32,
                pDescriptorRanges: ranges.as_ptr(),
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let root = host::root_signature_from_params(
        device,
        &[
            host::root_param_constants(0, WORDS),
            host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
            table,
            host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 1),
        ],
    )?;
    let code = include_bytes!(concat!(env!("OUT_DIR"), "/car.dxil"));
    // SAFETY: live signature and static DXIL, copied by CreateComputePipelineState.
    unsafe {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let heap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: GROUPS * VIEWS,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            ..Default::default()
        })?;
        let stride = device.GetDescriptorHandleIncrementSize(kind);
        let pipeline = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: code.as_ptr().cast(),
                BytecodeLength: code.len(),
            },
            ..Default::default()
        })?;
        Ok((root, pipeline, heap, stride))
    }
}

type Program = (
    ID3D12RootSignature,
    ID3D12PipelineState,
    ID3D12DescriptorHeap,
    u32,
);
fn program() -> Option<&'static Program> {
    static READY: std::sync::OnceLock<Option<Program>> = std::sync::OnceLock::new();
    let host = host::host()?;
    READY
        .get_or_init(|| {
            pipeline(&host.device)
                .map_err(|e| tracing::warn!(%e,"vehicle lab: pipeline"))
                .ok()
        })
        .as_ref()
}
pub fn warm_up() -> bool {
    program().is_some()
}
fn top_input(count: u32, instances: u64) -> D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
    D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
        NumDescs: count,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            InstanceDescs: instances,
        },
    }
}
impl Pass {
    pub fn create(list: &HostList, m: &Mesh) -> Option<Self> {
        let host = host::host()?;
        let device = host.device.cast::<ID3D12Device5>().ok()?;
        let cmd = list.list.cast::<ID3D12GraphicsCommandList4>().ok()?;
        let mut caps = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
        // SAFETY: matching feature structure and size.
        unsafe {
            device
                .CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS5,
                    (&raw mut caps).cast(),
                    size_of_val(&caps) as u32,
                )
                .ok()?;
        }
        if caps.RaytracingTier.0 < D3D12_RAYTRACING_TIER_1_1.0 {
            tracing::warn!("vehicle lab: inline ray queries are unavailable");
            return None;
        }
        let (root, pipeline, views, stride) = program()?.clone();
        let mesh = upload(&m.data)?;
        let index_start = m.vertices * m.stride;
        // SAFETY: every input is privately owned. The index range, vertex positions and sizes
        // have been validated. Resource allocation finishes before recording any GPU work.
        unsafe {
            let vb = mesh.GetGPUVirtualAddress();
            let make = |desc: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS| {
                let mut n = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
                device.GetRaytracingAccelerationStructurePrebuildInfo(desc, &mut n);
                if n.ResultDataMaxSizeInBytes == 0
                    || n.ResultDataMaxSizeInBytes > 64 << 20
                    || n.ScratchDataSizeInBytes > 64 << 20
                {
                    return None;
                }
                let r = buffer(
                    n.ResultDataMaxSizeInBytes,
                    D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
                    "vehicle AS",
                )?;
                Some((r, n))
            };
            // Reserve all GPU storage before recording the first command. If any
            // allocation fails the application can keep drawing its stock car.
            let mut bottom = Vec::with_capacity(5);
            let mut geometry = Vec::with_capacity(5);
            let (mut offset, mut bytes, mut scratch_bytes) = (0u32, 0u64, 0u64);
            for (part, &count) in m.parts.iter().enumerate() {
                if count == 0 {
                    continue;
                }
                let geom = D3D12_RAYTRACING_GEOMETRY_DESC {
                    Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                    Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
                    Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                        Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                            Transform3x4: 0,
                            IndexFormat: DXGI_FORMAT_R32_UINT,
                            VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                            IndexCount: count,
                            VertexCount: m.vertices,
                            IndexBuffer: vb + u64::from(index_start + offset * 4),
                            VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                                StartAddress: vb,
                                StrideInBytes: u64::from(m.stride),
                            },
                        },
                    },
                };
                let bottom_desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                    Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                    Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
                    NumDescs: 1,
                    DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                    Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                        pGeometryDescs: &geom,
                    },
                };

                let (resource, info) = make(&bottom_desc)?;
                scratch_bytes = scratch_bytes.max(info.ScratchDataSizeInBytes);
                bytes += info.ResultDataMaxSizeInBytes;
                bottom.push((resource, offset / 3, part));
                geometry.push(geom);
                offset += count;
            }
            let top_input = top_input(bottom.len() as u32, 0);
            let (top, tn) = make(&top_input)?;
            let scratch_bytes = scratch_bytes.max(tn.ScratchDataSizeInBytes).max(256);
            let build = buffer(
                scratch_bytes,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                "vehicle build scratch",
            )?;
            let scratch = buffer(
                tn.ScratchDataSizeInBytes.max(256),
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                "vehicle wheel scratch",
            )?;
            let environment = buffer(
                256,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                "vehicle illumination",
            )?;
            list.keep(&build);
            for ((target, _, _), geom) in bottom.iter().zip(&geometry) {
                let inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                    Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                    Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
                    NumDescs: 1,
                    DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                    Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                        pGeometryDescs: geom,
                    },
                };
                cmd.BuildRaytracingAccelerationStructure(
                    &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                        DestAccelerationStructureData: target.GetGPUVirtualAddress(),
                        Inputs: inputs,
                        SourceAccelerationStructureData: 0,
                        ScratchAccelerationStructureData: build.GetGPUVirtualAddress(),
                    },
                    None,
                );
                cmd.ResourceBarrier(&[order(target), order(&build)]);
            }
            list.note_gpu_work();
            tracing::info!(verts=m.vertices,triangles=m.indices/3,parts=?m.parts,textures=m.textures,geometry=m.data.len(),
                blas=bytes,tlas=tn.ResultDataMaxSizeInBytes,scratch=scratch_bytes,
                "vehicle lab: built original model");
            Some(Self {
                mesh,
                bottom,
                top,
                scratch,
                last_angles: std::sync::Mutex::new(None),
                root,
                pipeline,
                views,
                stride,
                next: AtomicU32::new(0),
                index_start,
                vertex_stride: m.stride,
                texture_table: index_start + m.indices * 4,
                pivots: m.pivots,
                extent: m.extent,
                environment,
            })
        }
    }

    /// The body and wheels each have a static triangle hierarchy. Rebuild only
    /// the five top-level instance transforms when wheel motion actually changes.
    fn pose(&self, list: &HostList, spin: f32, steer: f32) -> Option<()> {
        let mut previous = self.last_angles.lock().unwrap_or_else(|e| e.into_inner());
        let now = [spin.to_bits(), steer.to_bits()];
        if *previous == Some(now) {
            return Some(());
        }
        let cmd = list.list.cast::<ID3D12GraphicsCommandList4>().ok()?;
        let mut words = [0u8; 64 * 5];
        // SAFETY: All bottom-level structures remain owned by this pass.
        unsafe {
            for (row, (blas, base, part)) in words.chunks_exact_mut(64).zip(&self.bottom) {
                let transform = if *part == 0 {
                    super::wheels::transform([0.; 3], 0., 0.)
                } else {
                    let pivot = self.pivots[*part - 1];
                    super::wheels::transform(
                        pivot,
                        spin / pivot[2].abs().max(0.10),
                        if *part < 3 { steer } else { 0. },
                    )
                };
                row.copy_from_slice(&super::wheels::instance(
                    blas.GetGPUVirtualAddress(),
                    *base,
                    transform,
                ));
            }
            let bytes = upload(&words[..self.bottom.len() * 64])?;
            list.keep(&bytes);
            let inputs = top_input(self.bottom.len() as u32, bytes.GetGPUVirtualAddress());
            if previous.is_some() {
                cmd.ResourceBarrier(&[order(&self.top), order(&self.scratch)]);
            }
            cmd.BuildRaytracingAccelerationStructure(
                &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                    DestAccelerationStructureData: self.top.GetGPUVirtualAddress(),
                    Inputs: inputs,
                    SourceAccelerationStructureData: 0,
                    ScratchAccelerationStructureData: self.scratch.GetGPUVirtualAddress(),
                },
                None,
            );
            cmd.ResourceBarrier(&[order(&self.top)]);
            list.note_gpu_work();
        }
        *previous = Some(now);
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn dispatch(
        &self,
        list: &HostList,
        state: &mut crate::draw::State,
        depth: &ID3D12Resource,
        color: &ID3D12Resource,
        out: &ID3D12Resource,
        params: &Params,
        size: [u32; 2],
    ) -> bool {
        let Some(host) = host::host() else {
            return false;
        };
        let srv = |format| D3D12_SHADER_RESOURCE_VIEW_DESC {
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
        // SAFETY: the caller borrows precisely the depth/color SRVs and output UAV from this
        // frame's DLSS evaluation. There is a separate descriptor table per frame in flight.
        unsafe {
            let (d, c, o) = (depth.GetDesc(), color.GetDesc(), out.GetDesc());
            let df = match d.Format {
                DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS => DXGI_FORMAT_R32_FLOAT,
                DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => {
                    DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
                }
                DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => {
                    DXGI_FORMAT_R24_UNORM_X8_TYPELESS
                }
                DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_D16_UNORM => DXGI_FORMAT_R16_UNORM,
                f => f,
            };
            let cf = match c.Format {
                DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
                DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
                f => f,
            };
            let of = match o.Format {
                DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
                DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
                f => f,
            };
            if [df, cf, of]
                .iter()
                .any(|f| crate::rr::typeless(f.0 as u32) || f.0 == 0)
                || [d, c, o].iter().any(|r| {
                    r.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
                        || r.DepthOrArraySize != 1
                        || r.SampleDesc.Count != 1
                })
                || d.Flags.0 & D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0 != 0
                || c.Flags.0 & D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0 != 0
                || o.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 == 0
            {
                return false;
            }
            let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: of,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV {
                        MipSlice: 0,
                        PlaneSlice: 0,
                    },
                },
            };
            let serial = self.next.fetch_add(1, Relaxed);
            let id = (serial % GROUPS) * VIEWS;
            let cpu = |i| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: self.views.GetCPUDescriptorHandleForHeapStart().ptr
                    + ((id + i) * self.stride) as usize,
            };
            let gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: self.views.GetGPUDescriptorHandleForHeapStart().ptr
                    + u64::from(id * self.stride),
            };
            host.device
                .CreateShaderResourceView(depth, Some(&srv(df)), cpu(0u32));
            host.device
                .CreateShaderResourceView(color, Some(&srv(cf)), cpu(1u32));
            host.device.CreateUnorderedAccessView(
                out,
                None::<&ID3D12Resource>,
                Some(&write),
                cpu(2u32),
            );
            let cmd = &list.list;
            crate::cardzones::own(list, "SixM: vehicle preview");
            if self.pose(list, params[9][2], params[9][3]).is_none() {
                return false;
            }
            cmd.ResourceBarrier(&[order(out)]);
            cmd.SetDescriptorHeaps(&[Some(self.views.clone())]);
            cmd.SetComputeRootSignature(&self.root);
            cmd.SetPipelineState(&self.pipeline);
            cmd.SetComputeRoot32BitConstants(0, WORDS, params.as_ptr().cast(), 0);
            cmd.SetComputeRootShaderResourceView(1, self.top.GetGPUVirtualAddress());
            cmd.SetComputeRootShaderResourceView(2, self.mesh.GetGPUVirtualAddress());
            cmd.SetComputeRootDescriptorTable(3, gpu);
            cmd.SetComputeRootUnorderedAccessView(4, self.environment.GetGPUVirtualAddress());
            // One 8x8 group samples the scene once per car. All shading
            // workgroups then share its exposure and occlusion estimate.
            let marker = if serial == 0 { -2.0f32 } else { -1.0f32 };
            cmd.SetComputeRoot32BitConstant(0, marker.to_bits(), 42);
            cmd.ResourceBarrier(&[order(&self.environment)]);
            cmd.Dispatch(1, 1, 1);
            cmd.ResourceBarrier(&[order(&self.environment)]);
            cmd.SetComputeRoot32BitConstant(0, params[10][2].to_bits(), 42);
            cmd.Dispatch(size[0].div_ceil(8), size[1].div_ceil(8), 1);
            cmd.ResourceBarrier(&[order(out)]);
        }
        state.after_foreign(list);
        true
    }
}
