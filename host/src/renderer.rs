//! The methods of [`Renderer`]: the device, the pipelines, the textures and the samplers, the
//! buffers of the frame and of the retained instances, and the helpers of its buffers. The
//! struct is in lib.rs.

use super::*;
use crate::data::DrawPart;
use crate::objects::{Create, CreateView};
use std::sync::atomic::{AtomicU64, Ordering};

/// The bind group of the frame: the resources of the extension, the clusters of the lights,
/// the lights and the bones of the frame, the buffers of the retained instances, and the land grid.
#[track_caller]
pub(crate) fn frame_group(
    kept: &mut crate::gpu::KeptPair,
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    texture: &wgpu::TextureView,
    shadow_map: &wgpu::TextureView,
    shadow_sampler: &wgpu::Sampler,
    far_land_depth: &wgpu::TextureView,
    soft_depth: &wgpu::TextureView,
    point_light_shadows: &wgpu::TextureView,
    clusters: &Clusters,
    lights: &wgpu::Buffer,
    bones: &wgpu::Buffer,
    records: &wgpu::Buffer,
    light_indexes: &wgpu::Buffer,
    scenes: &wgpu::Buffer,
    retained_lights: &wgpu::Buffer,
    retained_bones: &wgpu::Buffer,
    influences: &wgpu::Buffer,
    effect_entries: &wgpu::Buffer,
    land_grid: &wgpu::Buffer,
) -> wgpu::BindGroup {
    kept.get(
        device,
        &wgpu::BindGroupDescriptor {
            label: Some("extension frame"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(texture),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: clusters.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: clusters.table.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: clusters.indexes.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: lights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: bones.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: records.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: light_indexes.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: scenes,
                        offset: 0,
                        size: core::num::NonZeroU64::new(SCENE_SIZE as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: retained_lights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: retained_bones.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: influences.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: effect_entries.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 15,
                    resource: land_grid.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 16,
                    resource: wgpu::BindingResource::TextureView(shadow_map),
                },
                wgpu::BindGroupEntry {
                    binding: 17,
                    resource: wgpu::BindingResource::Sampler(shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 18,
                    resource: wgpu::BindingResource::TextureView(far_land_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 19,
                    resource: wgpu::BindingResource::TextureView(soft_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 20,
                    resource: wgpu::BindingResource::TextureView(point_light_shadows),
                },
            ],
        },
    )
}

/// The entries of the layout of the frame group ([`frame_group`]): the extension's uniform, texture
/// and sampler, the clusters of the lights, the lights, the bones and the records of the frame,
/// the buffers of the retained instances, and the land grid. A function of its own, so that a test
/// counts the storage buffers of each stage against the limits of the request.
pub(crate) fn frame_layout_entries() -> Vec<wgpu::BindGroupLayoutEntry> {
    vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The clusters: only a pixel reads them. The vertex stage has room for 8
        // storage buffers, the default limit of a stage (binding 13).
        wgpu::BindGroupLayoutEntry {
            binding: 4,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 5,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The lights and the bones of the frame.
        wgpu::BindGroupLayoutEntry {
            binding: 6,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 7,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The records of the draws of the frame.
        wgpu::BindGroupLayoutEntry {
            binding: 8,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The retained instances: the light indexes, the scene of the view (a
        // dynamic offset selects it), the lights.
        wgpu::BindGroupLayoutEntry {
            binding: 9,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 10,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: core::num::NonZeroU64::new(SCENE_SIZE as u64),
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 11,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The bones of the skinned retained instances.
        wgpu::BindGroupLayoutEntry {
            binding: 12,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The bone influences of the shapes that the game skins in software. The vertex
        // stage reads 7 storage buffers with it.
        wgpu::BindGroupLayoutEntry {
            binding: 13,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The texture matrices of the table's texture effects. The vertex stage reads 8
        // storage buffers with it, the limit of `request::fixed_limits`.
        wgpu::BindGroupLayoutEntry {
            binding: 14,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The land grid of W811 (`land_grid.rs`): only a pixel of a land variant reads it. The
        // fragment stage reads 7 storage buffers with it, the vertex stage 8: the limit of
        // `request::fixed_limits`.
        wgpu::BindGroupLayoutEntry {
            binding: 15,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        // The extension's shadow map and its comparison sampler: only a pixel reads them.
        wgpu::BindGroupLayoutEntry {
            binding: 16,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 17,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            count: None,
        },
        // The depth of the distant land: only a pixel of a blend past the far plane reads it.
        wgpu::BindGroupLayoutEntry {
            binding: 18,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        // The depth before the sorted draws: only a soft particle reads it.
        wgpu::BindGroupLayoutEntry {
            binding: 19,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        // The shadow maps of the lamps: only a pixel reads them.
        wgpu::BindGroupLayoutEntry {
            binding: 20,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
    ]
}

/// The shadow map of a frame whose extension gives none: 1 texel at depth 1 in each layer, so
/// that every compare passes (no shadow).
pub fn no_shadow_map(device: &wgpu::Device, queue: &crate::queue::Queue) -> Rc<wgpu::TextureView> {
    let size = wgpu::Extent3d {
        width: 1,
        height: 1,
        depth_or_array_layers: SHADOW_MAP_LAYERS,
    };
    let texture = device.counted_texture(&wgpu::TextureDescriptor {
        label: Some("no shadow map"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth16Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let far = [u16::MAX; SHADOW_MAP_LAYERS as usize];
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&far),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(2),
            rows_per_image: Some(1),
        },
        size,
    );
    Rc::new(texture.counted_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    }))
}

/// The comparison sampler of the extension's shadow map: linear (a 2 x 2 compare of the
/// texels, PCF), clamp, and `LessEqual`: a pixel is lit where its depth from the sun is at most
/// the map's (the map holds the nearest caster; depth 0 at the sun, 1 at the far end).
pub fn shadow_compare_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.counted_sampler(&wgpu::SamplerDescriptor {
        label: Some("shadow compare"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    })
}

/// The size in bytes of the immediates of a cast of the table: `cast_view` of the world shader.
pub(crate) const CAST_VIEW_SIZE: u32 = 64;

/// The room of the cast arguments at first ([`Renderer::cast_args_room`]).
const CAST_ARGS_AT_FIRST: usize = 4096;

/// What a cast pipeline of the table depends on ([`Renderer::cast_pipeline`]): the vertex layout
/// and the face cull of the draw's key, the alpha test, and the depth format, the depth bias
/// and the unclipped depth of the extension's pass (a pass of the depth only).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct CastPipelineKey {
    pub(crate) fvf: u32,
    pub(crate) stride: u32,
    pub(crate) topology: u32,
    pub(crate) cull: u32,
    pub(crate) alpha: bool,
    pub(crate) depth: wgpu::TextureFormat,
    pub(crate) bias: wgpu::DepthBiasState,
    pub(crate) unclipped: bool,
}

/// The buffer of the arguments of the indirect draws of a frame.
pub(crate) fn indirect_buffer(device: &wgpu::Device, draws: usize) -> wgpu::Buffer {
    device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some("indirect draws"),
        size: (draws * ARGS_SIZE) as u64,
        usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Ends a run of draws: the arguments of the run go after those of the frame, and the pass
/// gets one indirect call for them. The arguments reach the GPU before the submit
/// (`upload_indirect`).
pub(crate) fn flush_run(
    pass: &mut wgpu::RenderPass<'static>,
    renderer: &mut Renderer,
    run_args: &mut Vec<IndirectArgs>,
    frame_args: &mut Vec<IndirectArgs>,
) {
    if run_args.is_empty() {
        return;
    }
    let offset = frame_args.len();
    frame_args.extend_from_slice(run_args);
    pass.multi_draw_indexed_indirect(&renderer.indirect_buffer, (offset * ARGS_SIZE) as u64, run_args.len() as u32);
    renderer.counts.indirect_calls += 1;
    renderer.counts.indirect_draws += run_args.len() as u32;
    run_args.clear();
}

/// The records of the draws of a frame.
pub(crate) fn record_buffer(device: &wgpu::Device, records: usize) -> wgpu::Buffer {
    device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some("draw records"),
        size: (records * RECORD_SIZE) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The inputs a vertex does not have, zeros, one entry for each instance the instance buffer
/// can hold: a draw's instances index both buffers, so this one must be as long.
pub(crate) fn defaults_buffer(device: &wgpu::Device, instances: usize) -> wgpu::Buffer {
    device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some("vertex defaults"),
        size: (instances * 64) as u64,
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: false,
    })
}

/// The instances of a frame.
pub(crate) fn instance_buffer(device: &wgpu::Device, instances: usize) -> wgpu::Buffer {
    device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some("instances"),
        size: (instances * INSTANCE_SIZE) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The part of the GPU time of a frame's made levels ([`Renderer::run_made_levels`]).
pub(crate) const MADE_LEVELS_PART: &str = "made mip levels";

/// The render passes of a frame that get a pair of time stamps, and the pair of the frame
/// after them.
pub(crate) const TIMING_PASSES: u32 = 126;

/// The named pairs of a frame (`stamps::Stamps`), after the pair of the frame.
pub(crate) const TIMING_NAMED: u32 = 96;

/// The staging buffers of the stamps: a frame whose resolve finds none free is not timed
/// (W847). A replay on Vulkan with no wait for the GPU found none free in every other frame
/// with three.
pub(crate) const TIMING_STAGING: usize = 8;

/// Takes a free staging buffer of `busy` for the frame, or counts the frame in `untimed`
/// when none is free.
pub(crate) fn take_staging(busy: &mut [bool], untimed: &mut u32) -> Option<usize> {
    let Some(slot) = busy.iter().position(|busy| !busy) else {
        *untimed += 1;
        return None;
    };
    busy[slot] = true;
    Some(slot)
}

/// The pairs of the parts of a frame, after the named pairs (W635): a frame goes to the GPU in
/// parts at a flush (`flush_split`), and the sum of its parts' spans is the GPU time of its
/// encoders' commands without the GPU's waits between them. A frame with more parts keeps
/// its last pair open to its end ([`Timing::part_end`]).
pub(crate) const TIMING_PARTS: u32 = 256;

pub(crate) const TIMING_QUERIES: u32 = 2 * (TIMING_PASSES + 1 + TIMING_NAMED + TIMING_PARTS);

/// The first query of the named pairs.
const NAMED_FIRST: u32 = 2 * (TIMING_PASSES + 1);

/// The first query of the parts' pairs.
const PARTS_FIRST: u32 = 2 * (TIMING_PASSES + 1 + TIMING_NAMED);

/// The span of one pair of stamps, in stamp steps: 0 for a pair that the frame did not
/// write whole (a stamp of 0, or an end not after its begin).
pub(crate) fn pair_span(begin: u64, end: u64) -> u64 {
    if begin != 0 && end > begin {
        end - begin
    } else {
        0
    }
}

/// The sum of the spans of a frame's parts, in stamp steps (W635): each part from its first
/// command to its last, so that the GPU's waits between the parts are left out.
pub(crate) fn parts_sum(parts: impl IntoIterator<Item = (u64, u64)>) -> u64 {
    parts.into_iter().map(|(begin, end)| pair_span(begin, end)).sum()
}

/// GPU time stamps: a pair for each render pass of the frame, and a pair for the frame
/// (when the adapter writes them outside a pass). They are resolved at the end of the
/// frame into one of [`TIMING_STAGING`] staging buffers, and read when the buffer is mapped,
/// frames later. The program waits for the GPU only when all of them are busy, and before the
/// report of a replay.
pub(crate) struct Timing {
    pub(crate) set: wgpu::QuerySet,
    pub(crate) resolve: wgpu::Buffer,
    pub(crate) staging: Vec<wgpu::Buffer>,
    /// The staging buffers that are mapped or being mapped, and the passes of the frame
    /// of each: a pair that no pass of the frame wrote keeps the stamps of an older frame.
    pub(crate) busy: Vec<bool>,
    pub(crate) slot_passes: Vec<u32>,
    pub(crate) ready: std::sync::mpsc::Receiver<usize>,
    pub(crate) sender: std::sync::mpsc::Sender<usize>,
    /// The passes of the frame with a pair.
    pub(crate) passes: u32,
    /// Nanoseconds for each stamp step.
    pub(crate) period: f32,
    /// The adapter writes stamps outside a pass: the frame has its pair.
    pub(crate) frame_stamps: bool,
    /// The named stamps of the frame in progress (shared with the extension), and the names
    /// of each staging buffer's frame.
    pub(crate) stamps: Rc<crate::stamps::Stamps>,
    pub(crate) slot_names: Vec<Vec<(&'static str, crate::stamps::StampKind)>>,
    /// The parts of the frame in progress that have a pair, and whether it had more parts
    /// than pairs; the same for each staging buffer's frame (W635).
    pub(crate) parts: u32,
    pub(crate) parts_overflow: bool,
    pub(crate) slot_parts: Vec<(u32, bool)>,
}

/// Only with `MGE_XE_GPU_TIME=1`: the stamps cost time at the end of each frame.
pub(crate) fn make_timing(device: &wgpu::Device, queue: &crate::queue::Queue) -> Option<Timing> {
    if !switches().gpu_time {
        return None;
    }
    timing_of(device, queue)
}

/// The stamps of `device`, or [`None`] when the adapter cannot write them.
fn timing_of(device: &wgpu::Device, queue: &crate::queue::Queue) -> Option<Timing> {
    if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        return None;
    }
    let size = TIMING_QUERIES as u64 * 8;
    let buffer = |usage| {
        device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("timing"),
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let (sender, ready) = std::sync::mpsc::channel();
    let set = device.counted_query_set(&wgpu::QuerySetDescriptor {
        label: Some("timing"),
        ty: wgpu::QueryType::Timestamp,
        count: TIMING_QUERIES,
    });
    let in_encoders = device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    let in_passes = device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES);
    let stamps = Rc::new(crate::stamps::Stamps::new(
        set.clone(),
        NAMED_FIRST,
        TIMING_NAMED,
        in_encoders,
        in_passes,
    ));
    Some(Timing {
        set,
        resolve: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST),
        staging: (0..TIMING_STAGING)
            .map(|_| buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST))
            .collect(),
        busy: vec![false; TIMING_STAGING],
        slot_passes: vec![0; TIMING_STAGING],
        ready,
        sender,
        passes: 0,
        period: queue.get_timestamp_period(),
        frame_stamps: device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS),
        stamps,
        slot_names: vec![Vec::new(); TIMING_STAGING],
        parts: 0,
        parts_overflow: false,
        slot_parts: vec![(0, false); TIMING_STAGING],
    })
}

impl Timing {
    /// The pair of the next render pass of the frame, or [`None`] when the frame has more
    /// passes than pairs.
    pub(crate) fn next_pass(&mut self) -> Option<u32> {
        let index = self.passes;
        if index >= TIMING_PASSES {
            return None;
        }
        self.passes += 1;
        Some(index)
    }

    /// The start of a frame: the stamp of the frame and the begin of its first part, when the
    /// adapter can write them.
    pub(crate) fn begin(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.passes = 0;
        self.parts = 0;
        self.parts_overflow = false;
        self.stamps.clear();
        if self.frame_stamps {
            encoder.write_timestamp(&self.set, 2 * TIMING_PASSES);
        }
        self.part_begin(encoder);
    }

    /// The end of a part of the frame, in its encoder before the submit at a flush. With all
    /// pairs used, the last pair stays open to the frame's end: that frame's sum then holds
    /// the waits after it, and it counts as an overflow.
    pub(crate) fn part_end(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if !self.frame_stamps || self.parts == 0 {
            return;
        }
        if self.parts < TIMING_PARTS {
            encoder.write_timestamp(&self.set, PARTS_FIRST + 2 * (self.parts - 1) + 1);
        } else {
            self.parts_overflow = true;
        }
    }

    /// The begin of the next part of the frame, in its new encoder after a flush.
    pub(crate) fn part_begin(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if !self.frame_stamps || self.parts >= TIMING_PARTS {
            return;
        }
        encoder.write_timestamp(&self.set, PARTS_FIRST + 2 * self.parts);
        self.parts += 1;
    }

    /// The end of a frame, before the submit: reads the staging buffers that are mapped,
    /// then resolves the stamps of this frame into a free one. Returns the buffer to map
    /// after the submit.
    pub(crate) fn end(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        counts: &mut Counts,
    ) -> Option<usize> {
        if self.busy.contains(&false) {
            crate::gpu::poll(device, wgpu::PollType::Poll);
        } else {
            // The ring is full: the program is TIMING_STAGING frames ahead of the GPU (a replay
            // with no marks has nothing else that waits). Wait for the GPU, so that this frame
            // is timed too, and count the wait: the busy time of the frame holds it (W847).
            counts.gpu_ring_waits += 1;
            crate::gpu::poll(device, wgpu::PollType::wait_indefinitely());
        }
        self.read_ready(counts);
        if self.frame_stamps {
            // The end of the last part (with all pairs used, of the pair that stayed open).
            if self.parts > 0 {
                encoder.write_timestamp(&self.set, PARTS_FIRST + 2 * (self.parts - 1) + 1);
            }
            encoder.write_timestamp(&self.set, 2 * TIMING_PASSES + 1);
        }
        let slot = take_staging(&mut self.busy, &mut counts.gpu_untimed)?;
        encoder.clear_buffer(&self.resolve, 0, None);
        encoder.resolve_query_set(&self.set, 0..TIMING_QUERIES, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.staging[slot], 0, TIMING_QUERIES as u64 * 8);
        self.slot_passes[slot] = self.passes;
        self.slot_parts[slot] = (self.parts, self.parts_overflow);
        self.slot_names[slot] = self.stamps.take_names();
        counts.gpu_named_most = counts.gpu_named_most.max(self.slot_names[slot].len() as u32);
        counts.gpu_named_refused += self.stamps.take_refused() as u64;
        Some(slot)
    }

    /// Before the report of a replay: waits for the GPU and reads the staging buffers that
    /// are still mapped or being mapped, so that the last frames are counted too (W847).
    pub(crate) fn drain(&mut self, device: &wgpu::Device, counts: &mut Counts) {
        crate::gpu::poll(device, wgpu::PollType::wait_indefinitely());
        self.read_ready(counts);
    }

    /// Reads the stamps of each staging buffer whose map is done into `counts`, and frees it.
    fn read_ready(&mut self, counts: &mut Counts) {
        while let Ok(slot) = self.ready.try_recv() {
            {
                let mapped = self.staging[slot].slice(..).get_mapped_range().expect("the time stamps");
                let stamp = |i: u32| u64::from_le_bytes(mapped[i as usize * 8..i as usize * 8 + 8].try_into().unwrap());
                let span = |i: u32| -> f64 { pair_span(stamp(2 * i), stamp(2 * i + 1)) as f64 * self.period as f64 };
                counts.gpu_passes += (0..self.slot_passes[slot]).map(span).sum::<f64>();
                // The frame: the sum of its parts (W635), and its span from the first stamp to
                // the last, which holds the GPU's waits between the parts.
                let (parts, overflow) = self.slot_parts[slot];
                let sum = parts_sum((0..parts).map(|p| (stamp(PARTS_FIRST + 2 * p), stamp(PARTS_FIRST + 2 * p + 1)))) as f64
                    * self.period as f64;
                let whole = span(TIMING_PASSES);
                if counts.gpu_frames == 0 {
                    counts.gpu_first = Some((sum, whole, parts));
                }
                counts.gpu_frame += sum;
                counts.gpu_frame_span += whole;
                counts.gpu_frame_parts += parts as u64;
                counts.gpu_part_overflows += overflow as u32;
                counts.gpu_frames += 1;
                for (i, &(name, kind)) in self.slot_names[slot].iter().enumerate() {
                    let time = span(NAMED_FIRST / 2 + i as u32);
                    match counts.gpu_named.iter_mut().find(|(n, k, _, _)| *n == name && *k == kind) {
                        Some(entry) => {
                            entry.2 += time;
                            entry.3 += 1;
                        }
                        None => counts.gpu_named.push((name, kind, time, 1)),
                    }
                }
            }
            self.staging[slot].unmap();
            self.busy[slot] = false;
        }
    }

    /// After the submit: asks for the map of the buffer of the frame.
    pub(crate) fn map(&self, slot: usize) {
        let sender = self.sender.clone();
        self.staging[slot].slice(..).map_async(wgpu::MapMode::Read, move |result| {
            if result.is_ok() {
                let _ = sender.send(slot);
            }
        });
    }
}

/// The bones of the skinned draws of the frame, matrices.
pub(crate) fn bone_buffer(device: &wgpu::Device, bones: usize) -> wgpu::Buffer {
    device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some("bones"),
        size: (bones * 64) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The window that the frames go into.
pub(crate) enum WindowTarget {
    /// A window of this program: a child of the game's window, or a window of its own.
    Own(std::sync::Arc<winit::window::Window>),
    /// The game's window itself (`MGE_XE_WINDOW=game`).
    Game(std::num::NonZeroIsize),
}

impl Renderer {
    /// The read of the BILERP maps of a draw of this object class (MGE_LINK_CLASS_*): the sky's
    /// filter for a class of the sky, None for any other ([`crate::sky_read::of_class`]).
    pub(crate) fn sky_filter(&self, class: u32) -> Option<SkyMapFilter> {
        crate::sky_read::of_class(self.sky_map_filter, class)
    }

    /// The maps of a material that have a texture, for a shape that the extension holds
    /// ([`HeldDraw::maps`]): `sets` is the number of texture coordinate sets of its geometry.
    pub(crate) fn held_maps(&self, m: &material::Material, sets: u32) -> Vec<HeldMap> {
        m.maps
            .iter()
            .enumerate()
            .filter(|(_, map)| map.present && map.texture != 0)
            .filter_map(|(index, map)| {
                let texture = self.textures.get(&map.texture)?.clone();
                let mut sampler = material::sampler_states(map.clamp, map.filter);
                // A texture with one level gets no mip filter [I: the engine's filter for a
                // texture with one level was not read].
                if texture.texture().mip_level_count() <= 1 {
                    sampler[4] = 0;
                }
                Some(HeldMap {
                    map: index,
                    texture,
                    set: map.set.min(sets.saturating_sub(1)),
                    sampler,
                })
            })
            .collect()
    }

    /// Makes the device through the one request of the crate (`request`). With a window,
    /// also the surface of the window, and the format of the target is a format of that
    /// surface. When no backend serves, the refusals come back for the caller to show and
    /// to end the program with `EXIT_GPU`.
    pub(crate) fn new(
        backends: wgpu::Backends,
        window: Option<WindowTarget>,
        wanted_format: wgpu::TextureFormat,
        extension_shader: String,
        texture_slots: u32,
        samples: u32,
    ) -> Result<(Renderer, Option<wgpu::Surface<'static>>), Vec<request::Refusal>> {
        let request = request::request(backends, window, wanted_format, texture_slots, samples)?;
        request.report();
        let request::Request {
            info,
            surface,
            device,
            queue,
            output_format,
            scene_format,
            present_modes,
            depth_format,
            samples,
            array_cap,
            sampler_cap,
            tier,
            ..
        } = request;
        gpu::watch(&device, &info);

        let multisample = (samples > 1).then(|| multisample::Multisample::new(&device, scene_format, samples));
        let depth_copy = depth_copy::DepthCopy::new(&device, depth_format, samples);
        // The game reads its render textures and its pixel reads as bytes: they keep the 8-bit
        // format that the caller wants (Bgra8Unorm live, Rgba8Unorm in a replay), whatever the
        // window takes and whatever the scene is drawn in.
        let texture_format = wanted_format;
        let wireframe = device.features().contains(wgpu::Features::POLYGON_MODE_LINE);
        let source = world_source_of(&extension_shader, tier);
        let (shader, world_fault) = world_module(&device, &source);
        let texture_entry = |binding: u32, count| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count,
        };
        let sampler_entry = |binding: u32, count| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count,
        };
        // Group 1: the binding arrays of tier A, or the 8 textures and 8 samplers of tier C.
        let array_entries: Vec<wgpu::BindGroupLayoutEntry> = match tier {
            request::TextureTier::A => vec![
                texture_entry(0, std::num::NonZeroU32::new(array_cap)),
                sampler_entry(1, std::num::NonZeroU32::new(sampler_cap)),
            ],
            request::TextureTier::C => (0..STAGES as u32)
                .map(|stage| texture_entry(stage, None))
                .chain((0..STAGES as u32).map(|stage| sampler_entry(STAGES as u32 + stage, None)))
                .collect(),
        };
        let array_layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(if tier == request::TextureTier::A {
                "draw texture arrays"
            } else {
                "draw textures of the stages"
            }),
            entries: &array_entries,
        });
        let frame_layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("extension frame"),
            entries: &frame_layout_entries(),
        });
        let pipeline_layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("draw"),
            // From the group that changes least to the one that changes most: the frame, the
            // arrays of the frame. The record of a draw is in the frame group, named by the
            // instance of the draw.
            bind_group_layouts: &[Some(&frame_layout), Some(&array_layout)],
            immediate_size: 0,
        });
        let white = Rc::new(
            device
                .counted_texture_with_data(
                    &queue,
                    &wgpu::TextureDescriptor {
                        label: Some("white"),
                        size: wgpu::Extent3d {
                            width: 1,
                            height: 1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    },
                    wgpu::util::TextureDataOrder::MipMajor,
                    &[255, 255, 255, 255],
                )
                .counted_view(&Default::default()),
        );
        let frame_uniform = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("extension frame"),
            size: 512,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_sampler = device.counted_sampler(&wgpu::SamplerDescriptor {
            label: Some("extension frame"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let clusters = Clusters::new(&device);
        let extension_lights = ExtensionLights::new(&device);
        let (first_lights, first_bones) = (light_buffer(&device, LIGHTS_AT_FIRST), bone_buffer(&device, BONES_AT_FIRST));
        let record_limit = ((device.limits().max_storage_buffer_binding_size as u64).min(device.limits().max_buffer_size)
            as usize
            / RECORD_SIZE)
            .min(MOST_RECORDS)
            .min(switches::switches().record_limit.unwrap_or(usize::MAX));
        println!(
            "draw records: room for {record_limit} in one binding ({} MB)",
            record_limit * RECORD_SIZE / (1 << 20)
        );
        let (first_slots, first_frame_records) = records_at_first(record_limit);
        let first_room = first_slots + first_frame_records;
        let first_records = record_buffer(&device, first_room);
        let defaults = defaults_buffer(&device, first_room);
        let first_light_indexes = light_index_buffer(&device, LIGHT_INDEXES_AT_FIRST);
        let first_scenes = scene_buffer(&device);
        let first_retained_lights = retained_light_buffer(&device, RETAINED_LIGHTS_AT_FIRST);
        let first_indirect = indirect_buffer(&device, RECORDS_AT_FIRST);
        let first_retained_bones = bone_buffer(&device, RETAINED_BONES_AT_FIRST);
        let first_effect_entries = effect_entry_buffer(&device, EFFECT_ENTRIES_AT_FIRST);
        let land_grid_buffer = land_grid::grid_buffer(&device);
        let influences = crate::influences::Influences::new(&device);
        let mut frame_kept = crate::gpu::KeptPair::default();
        let no_shadow_map = no_shadow_map(&device, &queue);
        let shadow_sampler = shadow_compare_sampler(&device);
        let no_far_land = no_shadow_map.texture().counted_view(&wgpu::TextureViewDescriptor {
            label: Some("no distant land depth"),
            dimension: Some(wgpu::TextureViewDimension::D2),
            array_layer_count: Some(1),
            ..Default::default()
        });
        let frame_group = Rc::new(frame_group(
            &mut frame_kept,
            &device,
            &frame_layout,
            &frame_uniform,
            &frame_sampler,
            &white,
            &no_shadow_map,
            &shadow_sampler,
            &no_far_land,
            &no_far_land,
            &no_shadow_map,
            &clusters,
            &first_lights,
            &first_bones,
            &first_records,
            &first_light_indexes,
            &first_scenes,
            &first_retained_lights,
            &first_retained_bones,
            &influences.buffer,
            &first_effect_entries,
            &land_grid_buffer,
        ));
        let timing = make_timing(&device, &queue);
        let stamps = timing
            .as_ref()
            .map_or_else(|| Rc::new(crate::stamps::Stamps::off()), |timing| timing.stamps.clone());
        let cast_layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("table cast, opaque"),
            bind_group_layouts: &[Some(&frame_layout)],
            immediate_size: CAST_VIEW_SIZE,
        });
        let cast_alpha_layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("table cast, alpha"),
            bind_group_layouts: &[Some(&frame_layout), Some(&array_layout)],
            immediate_size: CAST_VIEW_SIZE,
        });
        let maker = PipelineMaker {
            device: device.clone(),
            layout: pipeline_layout.clone(),
            cast_layout,
            cast_alpha_layout,
            vertex: shader.clone(),
            scene_format,
            texture_format,
            depth_format,
            wireframe,
            planted: source.contains(crate::CORE_MOD_FAULT_PLANT),
            fault_key: None,
            times: Default::default(),
        };
        let stage_shaders = crate::stage_shaders::StageShaders::new(switches().stage_shaders, &source);
        let renderer = Renderer {
            maker,
            stage_shaders,
            world: WorldShader {
                fault: world_fault,
                ..WorldShader::default()
            },
            frame_layout,
            frame_uniform,
            clusters,
            extension_lights,
            frame_sampler,
            no_shadow_map,
            no_far_land,
            far_land: [0.0; 4],
            far_land_bound: None,
            shadow_sampler,
            frame_group,
            frame_kept,
            light_buffer: first_lights,
            instance_buffer: instance_buffer(&device, first_room),
            instance_capacity: first_room,
            lights_known: FxHashMap::default(),
            timing,
            stamps: stamps.clone(),
            bone_buffer: first_bones,
            bone_capacity: BONES_AT_FIRST,
            retained_bone_buffer: first_retained_bones,
            effect_entry_buffer: first_effect_entries,
            land_grid_buffer,
            effect_entry_capacity: EFFECT_ENTRIES_AT_FIRST,
            retained_bone_capacity: RETAINED_BONES_AT_FIRST,
            // Before the move of the device into the renderer.
            cast_args: Rc::new(indirect_buffer(&device, CAST_ARGS_AT_FIRST)),
            device: Rc::new(device),
            scene_format,
            output_format,
            texture_format,
            present_modes,
            anisotropy: 1,
            sky_map_filter: SkyMapFilter::Engine,
            tone_at_end: false,
            samples,
            depth_format,
            multisample,
            depth_copy,
            depth_merge: None,
            line_pass: None,
            line_list: debug_lines::LineList::default(),
            light_lines: [0; 2],
            bound_lines: [0; 2],
            queue,
            shader,
            indirect: switches().indirect,
            indirect_buffer: Rc::new(first_indirect),
            indirect_capacity: RECORDS_AT_FIRST,
            indirect_written: 0,
            cast_args_capacity: CAST_ARGS_AT_FIRST,
            cast_args_used: 0,
            cast_pipelines: FxHashMap::default(),
            early_casts: None,
            scene_slots_most: 1,
            record_buffer: Rc::new(first_records),
            record_capacity: first_room,
            record_limit,
            record_staging: Vec::new(),
            record_count: 0,
            record_written: 0,
            record_extras: 0,
            record_peak: crate::gpu::Peak::default(),
            instance_len: 0,
            instance_extras: 0,
            light_capacity: LIGHTS_AT_FIRST,
            light_index_buffer: first_light_indexes,
            light_index_capacity: LIGHT_INDEXES_AT_FIRST,
            retained_light_buffer: first_retained_lights,
            retained_light_capacity: RETAINED_LIGHTS_AT_FIRST,
            scene_buffer: first_scenes,
            scene_main: SceneData::zeroed(),
            scene_slots_used: 1,
            retained_records: first_slots,
            retained_instances: first_slots,
            retained_instance_copy: Vec::new(),
            record_generation: 0,
            instance_generation: 0,
            pinned_textures: Vec::new(),
            pinned_free: Vec::new(),
            pinned_index: FxHashMap::default(),
            pinned_idle: Default::default(),
            pinned_in_frame: 0,
            pinned_samplers: Vec::new(),
            pinned_samplers_in_frame: 0,
            pipelines: FxHashMap::default(),
            debug_variant: 0,
            variant_shader: None,
            textures: FxHashMap::default(),
            texture_objects: FxHashMap::default(),
            made_levels: made_levels::MadeLevels::new(
                crate::switches::switches().made_levels_all == Some(true),
                crate::switches::switches().made_levels_ms.unwrap_or(made_levels::TARGET_MS),
            ),
            made_level_kinds: FxHashMap::default(),
            rgba8_levels: FxHashMap::default(),
            bump_textures: FxHashSet::default(),
            decoded: Default::default(),
            targets: FxHashMap::default(),
            surfaces: FxHashMap::default(),
            white,
            samplers: FxHashMap::default(),
            array_layout,
            array_cap: array_cap as usize,
            sampler_cap: sampler_cap as usize,
            frame_texture_slots: FxHashMap::default(),
            frame_texture_views: Vec::new(),
            frame_sampler_slots: FxHashMap::default(),
            frame_samplers: Vec::new(),
            array_group: None,
            array_variants: FxHashMap::default(),
            small_array_group: None,
            array_groups_dropped: false,
            small_slots_dropped: None,
            tier,
            stage_groups: StageGroups::default(),
            geometries: FxHashMap::default(),
            gone_textures: Vec::new(),
            companions: FxHashMap::default(),
            // Storage too: the morph pass writes the positions of a morphed geometry in place.
            // The tests read the vertices back (`tangent_pool_tests`).
            vertex_pool: pool::Pool::new(
                "game vertices",
                wgpu::BufferUsages::VERTEX
                    | wgpu::BufferUsages::STORAGE
                    | if cfg!(test) {
                        wgpu::BufferUsages::COPY_SRC
                    } else {
                        wgpu::BufferUsages::empty()
                    },
                VERTEX_CHUNK,
            ),
            index_pool: pool::Pool::new(
                "game indexes",
                wgpu::BufferUsages::INDEX | wgpu::BufferUsages::STORAGE,
                INDEX_CHUNK,
            ),
            influences,
            pbr: crate::switches::switches().pbr == Some(true),
            pbr_smoothness: false,
            retired: Vec::new(),
            retired_indexes: Vec::new(),
            retired_influences: Vec::new(),
            geometry_frame: 1,
            quad_indexes: None,
            particle_quads: None,
            morphs: None,
            tangents: None,
            materials: FxHashMap::default(),
            derived: FxHashMap::default(),
            defaults,
            screen_pipelines: FxHashMap::default(),
            screen_layout: None,
            screen_sampler: None,
            counts: Counts::default(),
            commands: Rc::new(FrameCommands::with_stamps(stamps.clone())),
        };
        Ok((renderer, surface))
    }

    /// The arrays of the textures and the samplers at the start of a frame. They stay from
    /// frame to frame with their group, so a frame with no new texture or sampler makes no
    /// group. They are laid out again (slot 0 white and a plain sampler, then the pinned
    /// slots, `pin_into_frame`) when the pinned part grew past its place, when the frame's own
    /// part grew past twice [`FRAME_RESERVE`], or when the room runs short. True when they
    /// were laid out again.
    pub(crate) fn begin_frame_arrays(&mut self) -> bool {
        // Tier C has no arrays: the groups of the sets stay with their textures.
        if self.tier == request::TextureTier::C {
            return false;
        }
        let laid_out = !self.frame_texture_views.is_empty();
        let pinned_grew =
            self.pinned_textures.len() > self.pinned_in_frame || self.pinned_samplers.len() > self.pinned_samplers_in_frame;
        let own = self.frame_texture_views.len().saturating_sub(self.pinned_in_frame + 1);
        let room_short = self.frame_texture_views.len() + FRAME_RESERVE > self.array_cap
            || self.frame_samplers.len() + 8 > self.sampler_cap;
        if laid_out && !pinned_grew && own <= 2 * FRAME_RESERVE && !room_short {
            self.counts.arrays_kept += 1;
            return false;
        }
        self.counts.arrays_laid_out += 1;
        self.frame_texture_slots.clear();
        self.frame_texture_views.clear();
        self.frame_sampler_slots.clear();
        self.frame_samplers.clear();
        self.forget_array_groups(array_change::LAID_OUT);
        self.frame_texture_views.push(self.white.clone());
        let plain = self.sampler(material::sampler_states(0, 0));
        self.frame_samplers.push(plain);
        true
    }

    /// The texture of a handle. A handle is the address of an object of the game's side:
    /// a released handle comes back for a later texture. A pinned slot of the arrays, and a
    /// slot of the frame, that holds the handle takes the new view.
    pub(crate) fn set_texture(&mut self, handle: u32, view: Rc<wgpu::TextureView>) {
        // Tier C: the groups that held the handle (another view, or the white of a texture
        // not known yet) are made again at their next use.
        if self.tier == request::TextureTier::C && !self.textures.get(&handle).is_some_and(|old| Rc::ptr_eq(old, &view)) {
            self.stage_groups.forget(handle);
        }
        let mut changed = false;
        let (texture_objects, rgba8_levels) = (&self.texture_objects, &self.rgba8_levels);
        if let Some(pinned) = self.pinned_textures.iter_mut().find(|p| p.handle == handle) {
            if !Rc::ptr_eq(&pinned.view, &view) {
                // A slot in use that held a texture takes another one under the same handle.
                // A handle is the serial of one object of the plugin's device, so this is the
                // same object with new content (a map tile). Other facts (size, levels,
                // format) mark a handle that named two objects: the instances of the slot
                // draw the wrong texture (the fault of 2026-10-27, addresses as handles).
                // A view of the same texture is the swap of made levels (`made_levels`): the
                // level 0 view of a texture gives way to the view of all its levels. So is a
                // swap between the texture of the handle and its Rgba8 levels (a bump map): the
                // format changes, the size and the levels do not. It is no sign of a handle that
                // named two objects, and it keeps the log lines free.
                let own = |texture: &wgpu::Texture| {
                    texture_objects.get(&handle).is_some_and(|(held, _)| held == texture)
                        || rgba8_levels.get(&handle) == Some(texture)
                };
                if pinned.view.texture() == view.texture() || (own(pinned.view.texture()) && own(view.texture())) {
                    self.made_levels.counts.swapped += 1;
                } else if pinned.uses != 0 && !Rc::ptr_eq(&pinned.view, &self.white) {
                    let (old, new) = (pinned.view.texture(), view.texture());
                    let facts = |t: &wgpu::Texture| (t.width(), t.height(), t.mip_level_count(), t.format());
                    let same = facts(old) == facts(new);
                    self.counts.pinned_replaced[same as usize] += 1;
                    if self.counts.pinned_replaced[0] + self.counts.pinned_replaced[1] <= 20 {
                        println!(
                            "texture slots: frame {}: the pinned slot of {handle:#x} ({} uses) takes another texture: {:?} before, {:?} now ({})",
                            self.counts.frames,
                            pinned.uses,
                            facts(old),
                            facts(new),
                            if same { "same facts" } else { "other facts" }
                        );
                    }
                }
                pinned.view = view.clone();
                changed = true;
            }
        }
        if let Some(&slot) = self.frame_texture_slots.get(&handle) {
            if !Rc::ptr_eq(&self.frame_texture_views[slot as usize], &view) {
                self.frame_texture_views[slot as usize] = view.clone();
                changed = true;
            }
        }
        if changed {
            self.forget_array_groups(array_change::TEXTURE_REPLACED);
            self.counts.textures_replaced += 1;
        }
        self.textures.insert(handle, view);
    }

    /// The slot of a texture of the game in the arrays of the frame: a new one for a handle
    /// the frame did not have. 0 (white) for no texture, an unknown handle, or a frame with
    /// more textures than the arrays hold.
    pub(crate) fn frame_texture_slot(&mut self, handle: u32) -> u32 {
        // Tier C: no slots; the group of the draw's set holds its textures.
        if handle == 0 || self.tier == request::TextureTier::C {
            return 0;
        }
        if let Some(&slot) = self.frame_texture_slots.get(&handle) {
            return slot;
        }
        let Some(view) = self.textures.get(&handle) else { return 0 };
        if self.frame_texture_views.len() >= self.array_cap {
            if self.counts.over_array_cap == self.counts.pinned_over {
                println!(
                    "texture slots: the room of {} is full in a frame; textures past it draw white: raise [runtime] renderer_texture_slots of mgeXE.toml",
                    self.array_cap
                );
            }
            self.counts.over_array_cap += 1;
            return 0;
        }
        let slot = self.frame_texture_views.len() as u32;
        self.frame_texture_views.push(view.clone());
        self.frame_texture_slots.insert(handle, slot);
        self.counts.most_frame_textures = self.counts.most_frame_textures.max(slot + 1);
        // The groups made so far lack this texture.
        self.forget_array_groups(array_change::TEXTURE_IN);
        slot
    }

    /// The slot of a sampler state in the arrays of the frame.
    pub(crate) fn frame_sampler_slot(&mut self, values: [u32; 5]) -> u32 {
        if self.tier == request::TextureTier::C {
            return 0;
        }
        if let Some(&slot) = self.frame_sampler_slots.get(&values) {
            return slot;
        }
        if self.frame_samplers.len() >= self.sampler_cap {
            return 0;
        }
        let sampler = self.sampler(values);
        let slot = self.frame_samplers.len() as u32;
        self.frame_samplers.push(sampler);
        self.frame_sampler_slots.insert(values, slot);
        self.forget_array_groups(array_change::SAMPLER_IN);
        slot
    }

    /// Drops the groups of the arrays (the group of the frame, its variants for the targets,
    /// and the small group): a view or a sampler of the arrays changed, or a slot came. The
    /// next use makes them again. The change of the arrays, `change` (one of [`array_change`]),
    /// marks the frame as changed in the count of the GPU objects ([`crate::objects::changed`]):
    /// the groups made again are its work, with or without a record of the game.
    pub(crate) fn forget_array_groups(&mut self, change: &'static str) {
        crate::objects::changed(change);
        self.array_group = None;
        self.array_variants.clear();
        if let Some((slots, _)) = self.small_array_group.take() {
            self.small_slots_dropped = Some(slots);
        }
        self.array_groups_dropped = true;
    }

    /// At the end of a frame whose change dropped the groups of the arrays: the group of the
    /// frame, and the small group for the slots that the dropped one had, are made again now.
    /// They bind the arrays that the next draws bind, so the group counts in the frame of the
    /// change, not in the first steady frame that draws with the arrays ([`crate::objects`]).
    /// The variants for the rendered targets wait for their first use.
    pub(crate) fn make_dropped_array_groups(&mut self) {
        if !std::mem::take(&mut self.array_groups_dropped) || self.tier == request::TextureTier::C {
            return;
        }
        if self.array_group.is_none() && !self.frame_texture_views.is_empty() {
            self.array_group_for(None);
        }
        if self.small_array_group.is_none() {
            if let Some(slots) = self.small_slots_dropped.take() {
                self.small_array_group(&slots);
            }
        }
    }

    /// The group of the arrays of the frame for a pass into `target` (a rendered texture of
    /// the game, or [`None`] for the back buffer or a target of the extension): the texture of
    /// the target shows white in it. Made once, kept for the frame.
    pub(crate) fn array_group_for(&mut self, target: Option<u32>) -> Rc<wgpu::BindGroup> {
        let hide = target.and_then(|handle| self.frame_texture_slots.get(&handle).copied());
        match hide {
            Some(slot) => {
                if let Some(group) = self.array_variants.get(&slot) {
                    return group.clone();
                }
            }
            None => {
                if let Some(group) = self.array_group.as_ref() {
                    return group.clone();
                }
            }
        }
        let mut views: Vec<&wgpu::TextureView> = self.frame_texture_views.iter().map(|view| &**view).collect();
        if let Some(slot) = hide {
            views[slot as usize] = &self.white;
        }
        let samplers: Vec<&wgpu::Sampler> = self.frame_samplers.iter().map(|sampler| &**sampler).collect();
        self.counts.array_groups_made += 1;
        let group = Rc::new(crate::gpu::frame_group(
            &self.device,
            &wgpu::BindGroupDescriptor {
                label: Some("draw texture arrays"),
                layout: &self.array_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureViewArray(&views),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::SamplerArray(&samplers),
                    },
                ],
            },
        ));
        match hide {
            Some(slot) => {
                self.array_variants.insert(slot, group.clone());
            }
            None => self.array_group = Some(group.clone()),
        }
        group
    }

    /// Tier C: the group of a set of the stages' textures and samplers, made at its first use
    /// and kept until one of its textures takes another view or goes ([`StageGroups::forget`]).
    /// A handle without a texture, and the target of the pass (`hide`), show white; a stage
    /// without a texture has the handle 0 and the sampler state 0, as in tier A.
    pub(crate) fn stage_group(
        &mut self,
        textures: [u32; STAGES],
        samplers: [[u32; 5]; STAGES],
        hide: Option<u32>,
    ) -> Rc<wgpu::BindGroup> {
        // A target that is not one of the set's textures changes nothing: one group for both.
        let hide = hide.filter(|handle| textures.contains(handle)).unwrap_or(0);
        let key = StageKey {
            textures,
            samplers,
            hide,
        };
        if let Some(group) = self.stage_groups.get(&key) {
            return group;
        }
        let views: Vec<Rc<wgpu::TextureView>> = textures
            .iter()
            .map(|&handle| {
                if handle == 0 || handle == hide {
                    self.white.clone()
                } else {
                    self.textures.get(&handle).cloned().unwrap_or_else(|| self.white.clone())
                }
            })
            .collect();
        let sampler_objects: Vec<Rc<wgpu::Sampler>> = samplers.iter().map(|&values| self.sampler(values)).collect();
        let mut entries: Vec<wgpu::BindGroupEntry> = views
            .iter()
            .enumerate()
            .map(|(stage, view)| wgpu::BindGroupEntry {
                binding: stage as u32,
                resource: wgpu::BindingResource::TextureView(view),
            })
            .collect();
        entries.extend(
            sampler_objects
                .iter()
                .enumerate()
                .map(|(stage, sampler)| wgpu::BindGroupEntry {
                    binding: (STAGES + stage) as u32,
                    resource: wgpu::BindingResource::Sampler(sampler),
                }),
        );
        self.counts.array_groups_made += 1;
        let group = Rc::new(crate::gpu::frame_group(
            &self.device,
            &wgpu::BindGroupDescriptor {
                label: Some("draw textures of the stages"),
                layout: &self.array_layout,
                entries: &entries,
            },
        ));
        self.stage_groups.insert(key, group.clone());
        group
    }

    /// A group of the arrays with only the textures of these slots of the frame, for draws
    /// into the back buffer, and the slot of each texture in it. The slot 0 of the frame stays
    /// 0: every draw samples all its stages, and an unused stage has the slot 0. The samplers
    /// are those of the frame. A bind of a group costs wgpu work for each of its textures.
    ///
    /// The group stays for the next frames that ask for the same slots, until a change of the
    /// arrays drops it with the group of the frame ([`Renderer::forget_array_groups`]): a
    /// steady frame makes no group. A group holds a place for each element of the layout's
    /// arrays in the backend (Direct3D 12 fills the rest of an array with null views), and that
    /// place comes back only when the GPU has run the frames that used it.
    pub(crate) fn small_array_group(&mut self, slots: &[u32]) -> crate::SmallArrays {
        let mut slots: Vec<u32> = slots.iter().copied().filter(|&slot| slot != 0).collect();
        slots.sort_unstable();
        slots.dedup();
        if let Some((kept, small)) = &self.small_array_group {
            if *kept == slots {
                self.counts.small_groups_kept += 1;
                return small.clone();
            }
        }
        let mut remap = FxHashMap::default();
        remap.insert(0, 0);
        let view = |slot: u32| {
            self.frame_texture_views
                .get(slot as usize)
                .map_or(&*self.white, |view| &**view)
        };
        let mut views: Vec<&wgpu::TextureView> = vec![view(0)];
        for &slot in &slots {
            remap.insert(slot, views.len() as u32);
            views.push(view(slot));
        }
        let samplers: Vec<&wgpu::Sampler> = self.frame_samplers.iter().map(|sampler| &**sampler).collect();
        self.counts.array_groups_made += 1;
        let group = Rc::new(crate::gpu::frame_group(
            &self.device,
            &wgpu::BindGroupDescriptor {
                label: Some("draw texture arrays, small"),
                layout: &self.array_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureViewArray(&views),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::SamplerArray(&samplers),
                    },
                ],
            },
        ));
        let small = (group, Rc::new(remap));
        self.small_array_group = Some((slots, small.clone()));
        small
    }

    /// Room in the buffer of the indirect draws for `draws` arguments. A new buffer when the
    /// room is short: only between the parts of a frame (the calls of a part name the buffer
    /// of their time, and the part is submitted before the next begins).
    pub(crate) fn reserve_indirect(&mut self, draws: usize) {
        if draws > self.indirect_capacity {
            self.indirect_capacity = draws.next_power_of_two();
            self.indirect_buffer = Rc::new(indirect_buffer(&self.device, self.indirect_capacity));
            self.indirect_written = 0;
        }
    }

    /// Puts the arguments of the indirect draws made since the last upload on the GPU.
    /// Before a submit.
    pub(crate) fn upload_indirect(&mut self, args: &[IndirectArgs]) {
        if args.len() > self.indirect_written {
            self.queue.write_buffer(
                &self.indirect_buffer,
                (self.indirect_written * ARGS_SIZE) as u64,
                bytemuck::cast_slice(&args[self.indirect_written..]),
            );
            self.indirect_written = args.len();
        }
    }

    /// Puts the arguments of one cast of the table on the GPU now, after the casts of the frame
    /// before it, and gives the buffer and the first argument's place. A new buffer when the room
    /// is short: the calls already made keep the buffer of their time.
    pub(crate) fn cast_args_room(&mut self, args: &[IndirectArgs]) -> (Rc<wgpu::Buffer>, usize) {
        if self.cast_args_used + args.len() > self.cast_args_capacity {
            self.cast_args_capacity = (self.cast_args_used + args.len()).next_power_of_two();
            self.cast_args = Rc::new(indirect_buffer(&self.device, self.cast_args_capacity));
            self.cast_args_used = 0;
        }
        let first = self.cast_args_used;
        self.queue
            .write_buffer(&self.cast_args, (first * ARGS_SIZE) as u64, bytemuck::cast_slice(args));
        self.cast_args_used += args.len();
        (self.cast_args.clone(), first)
    }

    /// The pipeline of a cast of the table ([`CastPipelineKey`]), made at its first use.
    pub(crate) fn cast_pipeline(&mut self, key: CastPipelineKey) -> Option<Rc<wgpu::RenderPipeline>> {
        if let Some(made) = self.cast_pipelines.get(&key) {
            return made.clone();
        }
        self.take_early_casts();
        if let Some(made) = self.cast_pipelines.get(&key) {
            return made.clone();
        }
        let (built, error) = crate::gpu::guarded(&self.device, || self.maker.build_cast(key, &self.shader));
        if let Some(error) = &error {
            println!("table cast: the pipeline of {key:?} failed: {error}");
        }
        let made = built.filter(|_| error.is_none()).map(Rc::new);
        self.cast_pipelines.insert(key, made.clone());
        made
    }

    /// Puts the instances of the frame into the instance buffer, with room after them for
    /// `copies` instances that the frame makes while it draws (`append_instances`).
    pub(crate) fn upload_instances(&mut self, instances: &[Instance], copies: usize) {
        let needed = self.retained_instances + instances.len() + copies;
        if needed > self.instance_capacity {
            self.instance_capacity = needed.next_power_of_two();
            self.instance_buffer = instance_buffer(&self.device, self.instance_capacity);
            self.defaults = defaults_buffer(&self.device, self.instance_capacity);
            self.instance_extras = 0;
            self.instance_generation = self.instance_generation.wrapping_add(1);
        }
        self.instance_len = instances.len();
        if !instances.is_empty() {
            self.queue.write_buffer(
                &self.instance_buffer,
                (self.retained_instances * INSTANCE_SIZE) as u64,
                bytemuck::cast_slice(instances),
            );
        }
    }

    /// Instances made while the frame draws, in a row, from the end of the room: the first,
    /// or [`None`] when the room is full.
    pub(crate) fn append_instances(&mut self, instances: &[Instance]) -> Option<u32> {
        if self.retained_instances + self.instance_len + self.instance_extras + instances.len() > self.instance_capacity {
            return None;
        }
        self.instance_extras += instances.len();
        let first = self.instance_capacity - self.instance_extras;
        self.queue.write_buffer(
            &self.instance_buffer,
            (first * INSTANCE_SIZE) as u64,
            bytemuck::cast_slice(instances),
        );
        Some(first as u32)
    }

    /// The record of a draw of the frame: its data, in the records of the frame after
    /// `upload_records`. Returns its index, or [`None`] when the records reached the device's
    /// limit of a storage binding: the draw is then not drawn (counted, and said once), and
    /// the rest of the frame draws.
    pub(crate) fn record(&mut self, data: &DrawData) -> Option<u32> {
        let count = data.frame_record_count();
        if self.retained_records + self.record_count + count > self.record_limit {
            if self.counts.records_over_limit == 0 {
                println!(
                    "draw records: the frame reached the limit of {} records; draws past it are not drawn",
                    self.record_limit
                );
            }
            self.counts.records_over_limit += 1;
            return None;
        }
        let index = self.retained_records + self.record_count;
        data.frame_records(&mut self.record_staging);
        self.record_count += count;
        self.counts.overflow_records += (count - 1) as u64;
        self.counts.draws_by_stages[(data.counts[1] as usize).min(STAGES)] += 1;
        Some(index as u32)
    }

    /// Puts the records made since the last upload on the GPU, with room after them for
    /// `copies` records of `record_now`. Before the draws of a part of the frame.
    pub(crate) fn upload_records(&mut self, copies: usize) {
        // At most the device's limit: the copies past it find no room (`record_now`). The peak
        // of the memory report takes the need before that cut.
        let wanted = self.retained_records + self.record_count + copies;
        self.record_peak.note((wanted * RECORD_SIZE) as u64);
        let needed = wanted.min(self.record_limit);
        if needed > self.record_capacity {
            self.record_capacity = needed.next_power_of_two().min(self.record_limit).max(self.record_capacity);
            self.record_buffer = Rc::new(record_buffer(&self.device, self.record_capacity));
            self.record_written = 0;
            self.record_extras = 0;
            self.record_generation = self.record_generation.wrapping_add(1);
        }
        if self.record_count > self.record_written {
            self.queue.write_buffer(
                &self.record_buffer,
                ((self.retained_records + self.record_written) * RECORD_SIZE) as u64,
                &self.record_staging[self.record_written * RECORD_SIZE..],
            );
            self.record_written = self.record_count;
        }
    }

    /// A record made while the frame draws, written at once, from the end of the room:
    /// its index, or [`None`] when the room is full.
    pub(crate) fn record_now(&mut self, data: &DrawData) -> Option<u32> {
        let count = data.frame_record_count();
        if self.retained_records + self.record_count + self.record_extras + count > self.record_capacity {
            return None;
        }
        self.record_extras += count;
        self.counts.overflow_records += (count - 1) as u64;
        let index = self.record_capacity - self.record_extras;
        let mut bytes = Vec::with_capacity(count * RECORD_SIZE);
        data.frame_records(&mut bytes);
        self.queue
            .write_buffer(&self.record_buffer, (index * RECORD_SIZE) as u64, &bytes);
        Some(index as u32)
    }

    /// A copy of a draw for this part of the frame: a record with `data`, and instances with
    /// the world matrices of the draw's that name it. The first instance, or [`None`] when the
    /// room of the records or of the instances is full.
    pub(crate) fn copy_of_draw(&mut self, data: &DrawData, instances: &[Instance]) -> Option<u32> {
        let began = std::time::Instant::now();
        let first = self.record_now(data).and_then(|record| {
            let copies: Vec<Instance> = instances
                .iter()
                .map(|instance| Instance {
                    world: instance.world,
                    record: [record, 0, 0, 0],
                })
                .collect();
            self.append_instances(&copies)
        });
        // W125: the time and the writes of the copies, for the report and the most of a frame.
        let seconds = began.elapsed().as_secs_f64();
        self.counts.draw_copy_seconds += seconds;
        self.counts.frame_write_seconds += seconds;
        if first.is_some() {
            self.counts.frame_writes += 2;
        }
        first
    }

    /// Puts the bones of the skinned draws of the frame into the bone buffer, as
    /// `upload_lights` does with the lights.
    pub(crate) fn upload_bones(&mut self, bones: &[[f32; 16]]) {
        if bones.len() > self.bone_capacity {
            self.bone_capacity = bones.len().next_power_of_two();
            self.bone_buffer = bone_buffer(&self.device, self.bone_capacity);
        }
        if !bones.is_empty() {
            self.queue.write_buffer(&self.bone_buffer, 0, bytemuck::cast_slice(bones));
        }
    }

    /// Puts the lights of the frame into the light buffer: all of them each time, because
    /// a write is before the commands of the frame in any case. The frame group, made after
    /// this, binds the buffer.
    pub(crate) fn upload_lights(&mut self, lights: &[LightData]) {
        if lights.len() > self.light_capacity {
            self.light_capacity = lights.len().next_power_of_two();
            self.light_buffer = light_buffer(&self.device, self.light_capacity);
        }
        if !lights.is_empty() {
            self.queue.write_buffer(&self.light_buffer, 0, bytemuck::cast_slice(lights));
        }
    }

    /// Makes a texture from a texture record.
    pub(crate) fn texture(&mut self, data: &[u8]) {
        let handle = word(data, 0);
        let (width, height, levels, d3d_format) = (word(data, 8), word(data, 12), word(data, 16), word(data, 20));
        let levels = levels as usize;
        let offsets = 36;
        let widths = offsets + (levels + 1) * 4;
        let heights = widths + levels * 4;
        let pixels = &data[heights + levels * 4..];
        // The size of a block (or 0), and the bytes of a pixel in the stream.
        let Some((format, block, source_bytes)) = texture_format(d3d_format) else {
            *self.counts.texture_formats.entry(d3d_format).or_default() += 1;
            return;
        };
        // The GPU takes a block format only for a size that is a multiple of 4.
        let (block_width, block_height) = format.block_dimensions();
        let decode = block != 0 && (width % block_width != 0 || height % block_height != 0);
        if decode && !crate::d3d::cpu_decodes(d3d_format) {
            *self.counts.texture_formats.entry(d3d_format).or_default() += 1;
            return;
        }
        let format = if decode { wgpu::TextureFormat::Bgra8Unorm } else { format };
        if decode {
            self.decoded.insert(handle);
        } else {
            self.decoded.remove(&handle);
        }
        let mut bytes = Vec::new();
        for level in 0..levels {
            let (w, h) = (
                word(data, widths + level * 4) as usize,
                word(data, heights + level * 4) as usize,
            );
            let size = if block != 0 {
                w.div_ceil(block_width as usize).max(1) * h.div_ceil(block_height as usize).max(1) * block
            } else {
                w * h * source_bytes
            };
            let from = word(data, offsets + level * 4) as usize;
            let to = (word(data, offsets + (level + 1) * 4) as usize).min(pixels.len());
            let start = bytes.len();
            if decode {
                let mut source = pixels[from.min(to)..to.min(from + size)].to_vec();
                source.resize(size, 0);
                bytes.extend_from_slice(&decode_dxt(d3d_format, w.max(1), h.max(1), &source));
                self.counts.textures_decoded += (level == 0) as u32;
            } else if expands(d3d_format) {
                let mut source = pixels[from.min(to)..to.min(from + size)].to_vec();
                source.resize(size, 0);
                bytes.extend_from_slice(&gpu_pixels(d3d_format, &source));
            } else {
                bytes.extend_from_slice(&pixels[from.min(to)..to.min(from + size)]);
                bytes.resize(start + size, 0);
            }
            if crate::d3d::opaque(d3d_format) {
                // No alpha in this format.
                for pixel in bytes[start..].chunks_exact_mut(4) {
                    pixel[3] = 255;
                }
            }
        }
        // A texture made again under its handle: a job of the old one goes.
        self.forget_made_levels(handle);
        if self.made_levels_texture(handle, data, format, levels, decode, &bytes) {
            return;
        }
        let texture = self.device.counted_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: Some("game texture"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: levels as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::MipMajor,
            &bytes,
        );
        self.set_texture(handle, Rc::new(texture.counted_view(&Default::default())));
        self.texture_objects.insert(handle, (texture, d3d_format));
        self.counts.textures += 1;
    }

    /// A texture record of one level that gets made levels (`made_levels`, W755): the texture
    /// with all its levels, level 0 written from `bytes`, a view of level 0 in place, and a job
    /// for the rest. False when the record does not qualify (`made_levels::wanted`, or a DXT1
    /// cut-out): the caller makes it as before.
    fn made_levels_texture(
        &mut self,
        handle: u32,
        data: &[u8],
        format: wgpu::TextureFormat,
        levels: usize,
        decode: bool,
        bytes: &[u8],
    ) -> bool {
        let (flags, width, height, d3d_format) = (word(data, 4), word(data, 8), word(data, 12), word(data, 20));
        if levels == 1 && flags & made_levels::TEXTURE_DYNAMIC == 0 {
            let kind = if decode {
                made_levels::CENSUS_DECODED
            } else {
                made_levels::Block::of_format(format).map_or(made_levels::CENSUS_OTHER, made_levels::Block::index)
            };
            self.made_levels.counts.census[made_levels::census_bin(width, height)][kind] += 1;
        }
        if !made_levels::wanted(levels as u32, width, height, format, flags, decode) {
            return false;
        }
        let Some(block) = made_levels::Block::of_format(format) else {
            return false;
        };
        if block == made_levels::Block::Bc1 && made_levels::has_cutout(bytes) {
            self.made_levels.counts.skipped_cutout += 1;
            return false;
        }
        let texture = self.device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("game texture, made levels"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: made_levels::full_levels(width, height),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            // The tests read the levels back (`made_levels_gpu_tests`).
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | if cfg!(test) {
                    wgpu::TextureUsages::COPY_SRC
                } else {
                    wgpu::TextureUsages::empty()
                },
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width / 4 * block.bytes()),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let role = if self.bump_textures.contains(&handle) {
            made_levels::Role::Bump
        } else {
            made_levels::Role::of_flags(flags)
        };
        self.set_texture(handle, Rc::new(level_zero_view(&texture)));
        self.made_level_kinds.insert(handle, (block, role));
        let source = made_levels::Source {
            held: texture.clone(),
            block,
            role,
        };
        // A slot of the table that pins the handle already draws the texture in the world: the
        // job starts now. Else it waits for the first use (`note_uses`).
        let loaded_unused = !self.is_pinned(handle);
        self.made_levels
            .queue(&self.device, handle, source, self.counts.frames, loaded_unused);
        self.texture_objects.insert(handle, (texture, d3d_format));
        self.counts.textures += 1;
        true
    }

    /// The textures whose levels are all made take the view of all their levels: a texture
    /// that its handle still holds (it was not made again since the job started).
    pub(crate) fn run_made_levels(&mut self, encoder: &mut wgpu::CommandEncoder) {
        // A part of its own in the GPU time, so that the cost of a frame's made levels is read
        // directly (W762 M1, criterion 1).
        let at = self.stamps.begin(encoder, MADE_LEVELS_PART, crate::stamps::StampKind::Part);
        let done = self.made_levels.run(&self.device, &self.queue, encoder, self.counts.frames);
        self.stamps.end(encoder, at);
        for made_levels::Done { handle, held, levels } in done {
            if !self.texture_objects.get(&handle).is_some_and(|(now, _)| *now == held) {
                continue;
            }
            if levels != held {
                self.rgba8_levels.insert(handle, levels.clone());
            }
            self.set_texture(handle, Rc::new(levels.counted_view(&Default::default())));
        }
    }

    /// The made levels of `handle` go: its job, its kind and its Rgba8 levels.
    fn forget_made_levels(&mut self, handle: u32) {
        self.made_levels.forget(handle);
        self.made_level_kinds.remove(&handle);
        self.rgba8_levels.remove(&handle);
    }

    /// The levels of `handle` are made again from level 0, with the role `role`: the view goes
    /// back to level 0 of the texture of the handle until the new job ends.
    fn remake_levels(&mut self, handle: u32, block: made_levels::Block, role: made_levels::Role) {
        let Some((texture, _)) = self.texture_objects.get(&handle) else {
            return;
        };
        let texture = texture.clone();
        self.made_level_kinds.insert(handle, (block, role));
        self.set_texture(handle, Rc::new(level_zero_view(&texture)));
        // After the swap: the check of a pinned slot knows the old view by this entry.
        self.rgba8_levels.remove(&handle);
        let source = made_levels::Source {
            held: texture,
            block,
            role,
        };
        self.made_levels
            .queue(&self.device, handle, source, self.counts.frames, false);
    }

    /// The textures of `pass` that a stage reads with a filter between levels: a first use for
    /// a texture whose made levels wait for it (`made_levels::MadeLevels::used`). The caller
    /// gives only the passes of a draw outside the UI scene.
    pub(crate) fn note_uses(&mut self, pass: &crate::Pass) {
        if !self.made_levels.waits_for_uses() {
            return;
        }
        for (index, stage) in pass.stages.iter().enumerate() {
            if stage.texture == 0 || !crate::sky_read::reads_levels(&stage.sampler) {
                continue;
            }
            self.made_levels.used(&self.device, stage.texture, self.counts.frames);
            // The PBR maps of stage 0's texture (W755) are read with stage 0's sampler
            // (`pbr_map` of shader.wgsl), so its use is theirs too.
            if index == 0 {
                if let Some(&[normal, spec, _]) = self.companions.get(&stage.texture) {
                    for map in [normal, spec].into_iter().filter(|&map| map != 0) {
                        self.made_levels.used(&self.device, map, self.counts.frames);
                    }
                }
            }
        }
    }

    /// The game wrote level 0 of a texture with made levels again: the levels below are old, so
    /// the view goes back to level 0 and a new job makes them again (verdict 1003, F4).
    fn made_levels_written_again(&mut self, handle: u32) {
        if let Some(&(block, role)) = self.made_level_kinds.get(&handle) {
            self.remake_levels(handle, block, role);
        }
    }

    /// The texture of `handle` is in the bump slot of a material: its texels are data, and its
    /// made levels are `Rgba8Unorm` with the plain mean (`made_levels::Role::Bump`, verdict
    /// 1017). A texture that has a job or made levels of another role (its material came after
    /// it) is made again as a bump map: the bump slot wins.
    pub(crate) fn mark_bump(&mut self, handle: u32) {
        if !self.bump_textures.insert(handle) {
            return;
        }
        let Some(&(block, role)) = self.made_level_kinds.get(&handle) else {
            return;
        };
        if role != made_levels::Role::Bump {
            self.made_levels.counts.remade_as_bump += 1;
            self.remake_levels(handle, block, made_levels::Role::Bump);
        }
    }

    /// The format of the colour target of a pass ([`PipelineKey::target`]).
    pub(crate) fn pass_format(&self, target: u32) -> wgpu::TextureFormat {
        target_format_of(target, self.scene_format, self.texture_format)
    }

    /// The pipeline for a draw in screen coordinates: a frame of a film. It does not blend:
    /// the film player of the game is the only caller of `DrawPrimitiveUP`
    /// (`CutscenePlayer_static::drawRect`), and it sets `D3DRS_ALPHABLENDENABLE` to 0 before
    /// its draws (`CutscenePlayer_static::setupD3DState` 0x64ECD0). `samples` and `target`
    /// ([`PipelineKey::target`]) are those of the pass that the draw goes into.
    pub(crate) fn screen_pipeline(&mut self, samples: u32, target: u32) -> wgpu::RenderPipeline {
        if self.screen_layout.is_none() {
            self.screen_layout = Some(self.device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("screen draw"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            }));
            self.screen_sampler = Some(self.device.counted_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }));
        }
        if let Some(pipeline) = self.screen_pipelines.get(&(samples, target)) {
            return pipeline.clone();
        }
        let module = self.device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen draw"),
            source: wgpu::ShaderSource::Wgsl(format!("{SCREEN_SHADER}{}", crate::request::store_wgsl()).into()),
        });
        let layout = self.device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("screen draw"),
            bind_group_layouts: &[self.screen_layout.as_ref()],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x2];
        let _long = crate::LongStep::begin();
        let pipeline = self.device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("screen draw"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 40,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: self.depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.pass_format(target),
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.screen_pipelines.insert((samples, target), pipeline.clone());
        pipeline
    }

    /// Makes a texture without pixels: the game made it with `CreateTexture` and writes each
    /// level later. `levels` 0 is all the levels down to 1 x 1.
    pub(crate) fn empty_texture(&mut self, handle: u32, width: u32, height: u32, levels: u32, d3d_format: u32) {
        let Some((format, block, _)) = texture_format(d3d_format) else {
            *self.counts.texture_formats.entry(d3d_format).or_default() += 1;
            return;
        };
        let (width, height) = (width.max(1), height.max(1));
        // The GPU takes a block format only for a size that is a multiple of 4. For each other
        // size this program makes the pixels of each level itself.
        let (block_width, block_height) = format.block_dimensions();
        let decode = block != 0 && (width % block_width != 0 || height % block_height != 0);
        if decode && !crate::d3d::cpu_decodes(d3d_format) {
            *self.counts.texture_formats.entry(d3d_format).or_default() += 1;
            return;
        }
        let format = if decode { wgpu::TextureFormat::Bgra8Unorm } else { format };
        if decode {
            self.decoded.insert(handle);
            self.counts.textures_decoded += 1;
        } else {
            self.decoded.remove(&handle);
        }
        // An empty texture under the handle of a texture with made levels: its job goes.
        self.forget_made_levels(handle);
        let all = 32 - width.max(height).leading_zeros();
        let levels = if levels == 0 { all } else { levels.min(all) };
        let texture = self.device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("game render target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.set_texture(handle, Rc::new(texture.counted_view(&Default::default())));
        self.texture_objects.insert(handle, (texture, d3d_format));
        self.counts.textures += 1;
    }

    /// Makes a texture that the game draws into, with a depth buffer of its size: the size that
    /// the game asked for, each side cut to the device's largest ([`target_size`]).
    pub(crate) fn render_texture(&mut self, handle: u32, width: u32, height: u32) {
        let asked = (width.max(1), height.max(1));
        let largest = self.device.limits().max_texture_dimension_2d;
        let (width, height) = target_size(asked, largest);
        if (width, height) != asked {
            self.counts.render_textures_cut += 1;
            if !self.counts.render_texture_cut_sizes.contains(&asked) {
                self.counts.render_texture_cut_sizes.push(asked);
                println!(
                    "rendered texture: the game asked for {} x {}, and the device's largest side is {largest}: made {width} x {height}",
                    asked.0, asked.1
                );
            }
        }
        let texture = target_texture(
            &self.device,
            width,
            height,
            self.texture_format,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
        );
        let depth = target_texture(
            &self.device,
            width,
            height,
            self.depth_format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let view = Rc::new(texture.counted_view(&Default::default()));
        self.set_texture(handle, view.clone());
        self.texture_objects.remove(&handle);
        self.targets.insert(
            handle,
            RenderTexture {
                texture,
                view,
                depth: Rc::new(depth.counted_view(&Default::default())),
                depth_texture: depth,
                size: (width, height),
                asked,
            },
        );
        self.counts.render_textures += 1;
    }

    /// The game copied pixels of its own into a texture that it draws into. `pixels` has 4
    /// bytes for each pixel, blue first, at the size that the game asked for.
    pub(crate) fn target_pixels(&mut self, handle: u32, width: u32, height: u32, pixels: &[u8]) {
        let Some(target) = self.targets.get(&handle) else { return };
        if target.asked != (width, height) || pixels.len() < (width * height * 4) as usize {
            self.counts.texture_updates_lost += 1;
            return;
        }
        let game_pixels = &pixels[..(width * height * 4) as usize];
        let (width, height) = target.size;
        let mut bytes = if target.size == target.asked {
            game_pixels.to_vec()
        } else {
            resample_nearest(game_pixels, target.asked, target.size)
        };
        if !matches!(
            self.texture_format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            for pixel in bytes.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.counts.target_copies += 1;
    }

    /// The game wrote a level of a texture again.
    pub(crate) fn texture_update(&mut self, data: &[u8]) {
        let (handle, level, width, height, size) = (
            word(data, 0),
            word(data, 4),
            word(data, 8),
            word(data, 12),
            word(data, 20) as usize,
        );
        let Some((texture, d3d_format)) = self.texture_objects.get(&handle) else {
            self.counts.texture_updates_lost += 1;
            *self
                .counts
                .lost_reasons
                .entry(format!(
                    "the texture is not one that this program made, format {:#x}",
                    word(data, 16)
                ))
                .or_default() += 1;
            return;
        };
        let decode = self.decoded.contains(&handle);
        let (block, row, rows, expected) = crate::d3d::level_layout(*d3d_format, width, height);
        if level >= texture.mip_level_count() || size < expected || data.len() < 24 + expected {
            self.counts.texture_updates_lost += 1;
            let reason = if level >= texture.mip_level_count() {
                "the texture has no such level"
            } else {
                "the record has too few bytes"
            };
            *self
                .counts
                .lost_reasons
                .entry(format!(
                    "{reason}, format {d3d_format:#x}, level {level} of {}, {width} x {height}",
                    texture.mip_level_count()
                ))
                .or_default() += 1;
            return;
        }
        let mut pixels = std::borrow::Cow::Borrowed(&data[24..24 + expected]);
        let (mut row, mut block) = (row, block);
        if decode {
            pixels = std::borrow::Cow::Owned(decode_dxt(*d3d_format, width as usize, height as usize, &pixels));
            (row, block) = (width * 4, 0);
        }
        let rows = if decode { height } else { rows };
        if expands(*d3d_format) {
            pixels = std::borrow::Cow::Owned(gpu_pixels(*d3d_format, &pixels));
        } else if crate::d3d::opaque(*d3d_format) {
            // No alpha in this format.
            for pixel in pixels.to_mut().chunks_exact_mut(4) {
                pixel[3] = 255;
            }
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(rows),
            },
            wgpu::Extent3d {
                width: if block != 0 { width.next_multiple_of(4) } else { width },
                height: if block != 0 { height.next_multiple_of(4) } else { height },
                depth_or_array_layers: 1,
            },
        );
        self.counts.texture_updates += 1;
        if level == 0 {
            self.made_levels_written_again(handle);
        }
    }

    /// A geometry record: resident buffers for the draws that name it. A new version of a
    /// geometry with the same layout goes into the ranges it has, so the draws and the table's
    /// slots that name them stay: true then.
    pub(crate) fn geometry(&mut self, data: &[u8]) -> bool {
        let clock = ticks::Clock::now();
        let (handle, fvf, stride, vertices, entries, strips) = (
            word(data, 0),
            word(data, 12),
            word(data, 16),
            word(data, 20),
            word(data, 24),
            word(data, 28),
        );
        let lengths = ((strips as usize * 2) + 3) & !3;
        let (vertex_at, index_at) = (32 + lengths, 32 + lengths + vertices as usize * stride as usize);
        let index_end = index_at + entries as usize * 2;
        if data.len() < index_end || stride == 0 {
            self.counts.geometry_bad += 1;
            return false;
        }
        let strip_lengths: Vec<u16> = (0..strips as usize)
            .map(|i| u16::from_le_bytes([data[32 + i * 2], data[33 + i * 2]]))
            .collect();
        self.counts.geometry_records += 1;
        self.counts.geometry_bytes += data.len() as u64;
        let (vertex_bytes, index_bytes) = (&data[vertex_at..index_at], &data[index_at..index_end]);
        // A shape that the game skins in software: its bone influences after the indexes. Its
        // vertices name them, so its record takes new ranges (`influences.rs`).
        let list = if fvf & FVF_INFLUENCES != 0 {
            let list = data
                .len()
                .checked_sub(index_end + 4)
                .filter(|_| stride >= 28)
                .and_then(|left| {
                    let bytes = word(data, index_end) as usize * crate::influences::ENTRY_BYTES as usize;
                    (bytes <= left).then(|| &data[index_end + 4..index_end + 4 + bytes])
                });
            let Some(list) = list else {
                self.counts.geometry_bad += 1;
                return false;
            };
            Some(list)
        } else {
            None
        };
        // With tangents (W767) the vertices in the pool are wider by the tangent: the pool's
        // format and stride. A compute pass before the draws makes them
        // ([`Renderer::flush_tangents`]), only for a geometry that a normal map uses: the game
        // sends the shapes of the sky again in each frame, and no draw reads their tangents.
        let with_tangents = self.pbr && crate::tangents::Layout::of(fvf, stride).is_some();
        let tangents_used = self.geometries.get(&handle).is_some_and(|old| old.tangents_used);
        let (pool_fvf, pool_stride) = if with_tangents {
            if tangents_used {
                self.tangent_pass().want(handle);
            }
            (fvf | crate::tangents::FVF_TANGENTS, stride + crate::tangents::TANGENT_BYTES)
        } else {
            (fvf, stride)
        };
        let same_layout = self.geometries.get(&handle).filter(|old| {
            list.is_none()
                && old.unique == Some(word(data, 4))
                && old.fvf == pool_fvf
                && old.stride == pool_stride
                && old.game_stride == stride
                && old.entries == entries
                && old.strips == strip_lengths
        });
        // A draw of this frame named the ranges already (the screen polygon of each blob of the
        // fog of war): the write would land before that draw too.
        let drawn_in_frame = same_layout.is_some_and(|old| old.drawn_in == self.geometry_frame);
        if drawn_in_frame {
            self.counts.geometry_drawn_in_frame += 1;
        }
        if let Some((Some(vertex_range), Some(index_range))) = same_layout
            .filter(|_| !drawn_in_frame)
            .map(|old| (old.vertex_range.as_ref(), old.index_range.as_ref()))
        {
            let fits = |range: &pool::Range, bytes: &[u8]| (bytes.len() as u64).next_multiple_of(4).max(4) == range.size;
            let pool_bytes = crate::tangents::pool_vertices(vertex_bytes, stride, with_tangents);
            if fits(vertex_range, &pool_bytes) && fits(index_range, index_bytes) {
                pool::Pool::rewrite(&self.queue, vertex_range, &pool_bytes);
                pool::Pool::rewrite(&self.queue, index_range, index_bytes);
                // The new positions: their bound, and no morph until the next step.
                if let Some(old) = self.geometries.get_mut(&handle) {
                    old.bound = crate::bound::geometry_bound(fvf, stride, vertex_bytes, None);
                    old.morph_sphere = None;
                }
                self.counts.geometry_in_place += 1;
                self.counts.times[TIME_BUFFERS] += clock.elapsed();
                return true;
            }
        }
        // The bound from the record's own bytes, before the list's entries are moved.
        let bound = crate::bound::geometry_bound(fvf, stride, vertex_bytes, list);
        let (moved, influence_range) = match list {
            Some(list) => {
                let (range, first) = self.influences.put(&self.device, &self.queue, list);
                (
                    Some(crate::influences::moved_vertices(vertex_bytes, stride as usize, first)),
                    Some(range),
                )
            }
            None => (None, None),
        };
        let vertex_bytes = moved.as_deref().unwrap_or(vertex_bytes);
        // The tangents go last, after the moves of the influences with the game's stride.
        let pool_bytes = crate::tangents::pool_vertices(vertex_bytes, stride, with_tangents);
        let vertex_range = self
            .vertex_pool
            .take(&self.device, &self.queue, &pool_bytes, u64::from(pool_stride));
        let index_range = self.index_pool.take(&self.device, &self.queue, index_bytes, 4);
        let geometry = Geometry {
            influence_range,
            bones_needed: list.map_or(0, crate::influences::bones_needed),
            fvf: pool_fvf,
            stride: pool_stride,
            game_stride: stride,
            entries,
            strips: strip_lengths,
            vertex: vertex_range.buffer.clone(),
            index: index_range.buffer.clone(),
            base_vertex: (vertex_range.offset / u64::from(pool_stride)) as i32,
            first_index: (index_range.offset / 2) as u32,
            vertex_range: Some(vertex_range),
            index_range: Some(index_range),
            unique: Some(word(data, 4)),
            uv: None,
            drawn_in: 0,
            particles: false,
            bound,
            morph_sphere: None,
            tangents_used,
        };
        self.put_geometry(handle, geometry);
        self.counts.times[TIME_BUFFERS] += clock.elapsed();
        false
    }

    /// The compute pass of the tangents; the first call makes its pipelines.
    fn tangent_pass(&mut self) -> &mut crate::tangents::TangentPass {
        self.tangents
            .get_or_insert_with(|| crate::tangents::TangentPass::new(&self.device))
    }

    /// A draw with a normal map names the geometry `handle`: the pass before the frame's draws makes
    /// its tangents, now and for each new version of it.
    pub(crate) fn use_tangents(&mut self, handle: u32) {
        let Some(geometry) = self.geometries.get_mut(&handle).filter(|g| !g.tangents_used) else {
            return;
        };
        geometry.tangents_used = true;
        if geometry.fvf & crate::tangents::FVF_TANGENTS != 0 {
            self.tangent_pass().want(handle);
        }
    }

    /// The tangents of the geometries that wait for them (W767), into the frame's commands: before
    /// its morphs, which change the positions, and before its draws.
    pub(crate) fn flush_tangents(&mut self) {
        if let Some(pass) = self.tangents.as_mut() {
            let (geometries, vertices) = pass.flush(&self.device, &self.commands, &self.geometries);
            self.counts.tangent_geometries += geometries;
            self.counts.tangent_vertices += vertices;
        }
    }

    /// Puts a geometry under its handle. The ranges of the geometry it replaces go back to the
    /// pools after the frame: the draws of this frame may still use them.
    fn put_geometry(&mut self, handle: u32, geometry: Geometry) {
        if let Some(old) = self.geometries.insert(handle, geometry) {
            self.retired.extend(old.vertex_range);
            self.retired_indexes.extend(old.index_range);
            self.retired_influences.extend(old.influence_range);
        }
    }

    /// A geometry data of the game was destroyed (`GEOMETRY_GONE`): its geometry goes, and its
    /// ranges go back to the pools after the frame. Only a geometry of the same unique id goes
    /// (the quads of particles have none: they go too). True when a geometry went.
    pub(crate) fn geometry_gone(&mut self, handle: u32, unique: u32) -> bool {
        if !self
            .geometries
            .get(&handle)
            .is_some_and(|g| g.unique.is_none_or(|id| id == unique))
        {
            self.counts.geometries_gone_not_held += 1;
            return false;
        }
        if let Some(old) = self.geometries.remove(&handle) {
            self.retired.extend(old.vertex_range);
            self.retired_indexes.extend(old.index_range);
            self.retired_influences.extend(old.influence_range);
        }
        if let Some(morphs) = self.morphs.as_mut() {
            morphs.gone(handle, unique);
        }
        self.counts.geometries_gone += 1;
        true
    }

    /// The targets of a geometry's morph ([`tag::MORPH_TARGETS`]): the handle, the unique id,
    /// the targets, the vertices of a target, then the positions.
    pub(crate) fn morph_targets(&mut self, data: &[u8]) {
        let (handle, unique, count, vertices) = (word(data, 0), word(data, 4), word(data, 8), word(data, 12));
        let floats = (count as usize) * (vertices as usize) * 3;
        if data.len() < 16 + floats * 4 {
            self.counts.short_records += 1;
            return;
        }
        let values: Vec<f32> = data[16..16 + floats * 4]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let device = self.device.clone();
        let morphs = self.morphs.get_or_insert_with(|| morph::Morphs::new(&device));
        morphs.put_targets(&self.device, &self.queue, handle, unique, count, vertices, &values);
        self.counts.morph_targets += 1;
    }

    /// The weights of a new revision of a geometry ([`tag::MORPH_WEIGHTS`]): the handle, the
    /// unique id, the number of weights, then the weights.
    pub(crate) fn morph_weights(&mut self, data: &[u8]) {
        let (handle, unique, count) = (word(data, 0), word(data, 4), word(data, 8) as usize);
        if data.len() < 12 + count * 4 {
            self.counts.short_records += 1;
            return;
        }
        let weights: Vec<f32> = (0..count).map(|i| float(data, 12 + i * 4)).collect();
        let (Some(morphs), Some(geometry)) = (
            self.morphs.as_mut(),
            self.geometries.get(&handle).filter(|g| g.unique == Some(unique)),
        ) else {
            self.counts.morph_missing += 1;
            return;
        };
        if morphs.step(&self.device, handle, unique, &weights, geometry) {
            let sphere = morphs.sphere(handle, &weights);
            if let Some(geometry) = self.geometries.get_mut(&handle) {
                // The job writes the positions: with no sphere of them there is no bound until
                // the next record.
                match sphere {
                    Some(sphere) => geometry.morph_sphere = Some(sphere),
                    None => geometry.bound = None,
                }
            }
        }
    }

    /// The compute pass of the frame's morphs, into the frame's commands: before its draws.
    pub(crate) fn flush_morphs(&mut self) {
        if let Some(morphs) = self.morphs.as_mut() {
            morphs.flush(&self.device, &self.queue, &self.commands);
        }
    }

    /// The morph counts for the report: the steps made and those not made.
    pub(crate) fn morph_counts(&self) -> (u64, u64) {
        self.morphs.as_ref().map_or((0, 0), |m| (m.steps, m.skipped))
    }

    /// A texture or a level surface of the plugin's device was freed (`TEXTURE_GONE`). A level
    /// surface goes at once. A texture goes at the start of the next frame
    /// (`drop_gone_textures`): the items of the frame in progress run at its end, and a
    /// target change among them can name the texture (the game draws into a rendered texture,
    /// sets another target, then frees it, in one frame). A pinned slot keeps its view until
    /// the instances that use it go.
    pub(crate) fn texture_gone(&mut self, handle: u32) {
        // The maps of a base go with it at once: a texture that comes later at the same handle
        // has its own record of maps, or none. A draw of this frame does not name a freed base.
        self.companions.remove(&handle);
        let surface = self.surfaces.remove(&handle).is_some();
        match self.textures.get(&handle) {
            Some(view) => self.gone_textures.push((handle, view.clone())),
            None if surface => self.counts.textures_gone += 1,
            None => self.counts.textures_gone_not_held += 1,
        }
    }

    /// The record `TEXTURE_COMPANIONS` (W755): the PBR maps of a base texture. Without
    /// [`Renderer::pbr`] the record is ignored, so the draws are those of a stream without it.
    /// `base_pinned`: a slot of the table had pinned the base already (a count).
    pub(crate) fn texture_companions(&mut self, base: u32, maps: [u32; 3], base_pinned: bool) {
        if !self.pbr {
            self.counts.pbr_records_ignored += 1;
            return;
        }
        self.counts.pbr_records += 1;
        if base_pinned {
            self.counts.pbr_after_pin += 1;
        }
        self.companions.insert(base, maps);
    }

    /// The PBR maps of a draw whose stage 0 reads `base` (W755): the handles of the normal map
    /// (0 for none) and of the spec map, and the flags of `pbr.z` ([`crate::PBR_NORMAL`] and the
    /// plugin's). `None` when the base has no spec map, or when
    /// the draw cannot take the PBR light ([`Renderer::pbr_stage`]): tier C, a map not held, or a
    /// stage 0 that does not multiply the texture by the light.
    pub(crate) fn pbr_maps(&mut self, data: &DrawData, base: u32) -> Option<[u32; 3]> {
        let &[normal, spec, flags] = self.companions.get(&base)?;
        if spec == 0 {
            return None;
        }
        let held = |handle: u32| self.textures.contains_key(&handle);
        let normal = if held(normal) { normal } else { 0 };
        if self.tier != request::TextureTier::A || !held(spec) || !Self::pbr_stage(data) {
            self.counts.pbr_refused += 1;
            return None;
        }
        let mut flags = flags & 3;
        if self.pbr_smoothness {
            flags |= crate::draw_bits::PBR_SMOOTHNESS;
        }
        if normal != 0 {
            flags |= crate::PBR_NORMAL;
        }
        Some([normal, spec, flags])
    }

    /// Writes the PBR maps of stage 0's texture `base` (W755) into the record `data` of a draw of
    /// `geometry`, whose tangents the normal map needs ([`Renderer::use_tangents`]): none
    /// without the table of the maps ([`Renderer::pbr`]), with `on` false, or when the draw
    /// has none ([`Renderer::pbr_maps`]). `slots` gives the slots of the handles of the normal
    /// and the spec map: those that decide (0: none) and those that the record names. A spec map
    /// without a slot (a full room gives slot 0, the white texture) gives no PBR light; a normal
    /// map without one drops [`crate::PBR_NORMAL`]. Returns the deciding slots when the record
    /// takes the PBR light ([`crate::PBR_BIT`]), else 0s.
    pub(crate) fn set_pbr(
        &mut self,
        data: &mut DrawData,
        geometry: u32,
        base: u32,
        on: bool,
        slots: impl FnOnce(&mut Renderer, [u32; 2]) -> ([u32; 2], [u32; 2]),
    ) -> [u32; 2] {
        data.pbr = [0; 4];
        let maps = (on && !self.companions.is_empty())
            .then(|| self.pbr_maps(data, base))
            .flatten();
        let Some([normal, spec, flags]) = maps else {
            return [0; 2];
        };
        let (decide, named) = slots(self, [normal, spec]);
        if decide[1] == 0 {
            return [0; 2];
        }
        let flags = if decide[0] == 0 { flags & !crate::PBR_NORMAL } else { flags };
        if flags & crate::PBR_NORMAL != 0 {
            self.use_tangents(geometry);
        }
        data.pbr = [named[0], named[1], flags, 0];
        data.counts[3] |= crate::PBR_BIT;
        self.counts.pbr_draws += 1;
        decide
    }

    /// The draw is lit, its vertices have normals, and stage 0 multiplies its texture by the
    /// light (MODULATE of the texture and the diffuse colour, which is the current colour at
    /// stage 0). The PBR light keeps the stages and their exposure only for such a draw: the
    /// stage multiplies the base texel by the shade colour, and a pure power of a product is the
    /// product of the powers (design W755 section 3.2).
    pub(crate) fn pbr_stage(data: &DrawData) -> bool {
        const MODULATE: u32 = 4;
        const DIFFUSE: u32 = 0;
        const CURRENT: u32 = 1;
        const TEXTURE: u32 = 2;
        let [operation, first, second, _] = data.stages[0].color;
        let light = |argument: u32| argument == DIFFUSE || argument == CURRENT;
        let multiplies =
            operation == MODULATE && ((first == TEXTURE && light(second)) || (light(first) && second == TEXTURE));
        data.flags[0] != 0 && data.flags[1] != 0 && data.counts[1] >= 1 && multiplies
    }

    /// The report's line of the PBR maps (W755): with [`Renderer::pbr`], or when records of
    /// the maps came without it (a capture made with the maps on).
    pub(crate) fn pbr_line(&self) -> Option<String> {
        let wanted = self.pbr || self.counts.pbr_records_ignored != 0;
        wanted.then(|| {
            format!(
                "pbr: {} bases with maps; records {} taken, {} ignored, {} after a pin; draws {} with the maps, {} refused",
                self.companions.len(),
                self.counts.pbr_records,
                self.counts.pbr_records_ignored,
                self.counts.pbr_after_pin,
                self.counts.pbr_draws,
                self.counts.pbr_refused
            )
        })
    }

    /// The textures freed in the frame before go. A handle that got a new texture since its
    /// free (the address came back) keeps the new one.
    pub(crate) fn drop_gone_textures(&mut self) {
        for (handle, view) in std::mem::take(&mut self.gone_textures) {
            if !self.textures.get(&handle).is_some_and(|now| Rc::ptr_eq(now, &view)) {
                self.counts.textures_gone_replaced += 1;
                continue;
            }
            self.textures.remove(&handle);
            self.stage_groups.forget(handle);
            self.texture_objects.remove(&handle);
            self.targets.remove(&handle);
            self.decoded.remove(&handle);
            self.forget_made_levels(handle);
            // The address can come back for another texture: its material marks it again.
            self.bump_textures.remove(&handle);
            // The arrays stay from frame to frame: a slot of the frame's own part lets the
            // texture go. A pinned slot goes with its last use, or here when it has none.
            self.free_idle_slot(handle);
            if let Some(&slot) = self.frame_texture_slots.get(&handle) {
                if slot as usize > self.pinned_in_frame {
                    self.frame_texture_views[slot as usize] = self.white.clone();
                    self.frame_texture_slots.remove(&handle);
                    self.forget_array_groups(array_change::TEXTURE_OUT);
                }
            }
            self.counts.textures_gone += 1;
        }
    }

    /// One line of what the helper holds for the handles of the game: textures, geometry,
    /// materials, and the frees so far. The bytes of the textures are those of their colour
    /// ([`texture_bytes`]); the depth of a rendered texture is not in them.
    pub(crate) fn held_line(&self) -> String {
        let mb = |bytes: u64| bytes as f64 / 1e6;
        let written: u64 = self.texture_objects.values().map(|(texture, _)| bytes_of(texture)).sum();
        let rendered: u64 = self.targets.values().map(|target| bytes_of(&target.texture)).sum();
        format!(
            "held: {} textures ({} with pixels written here, {:.1} MB; {} rendered, {:.1} MB), {} level surfaces; {} geometries, the vertex pool {:.1} of {:.1} MB, the index pool {:.1} of {:.1} MB; {} materials ({} derived); {} texture groups of the stages (tier c); gone: {} materials, {} textures ({} not held, {} replaced before their removal), {} geometries ({} not held), {} instances whose geometry went",
            self.textures.len(),
            self.texture_objects.len(),
            mb(written),
            self.targets.len(),
            mb(rendered),
            self.surfaces.len(),
            self.geometries.len(),
            mb(self.vertex_pool.used),
            mb(self.vertex_pool.capacity()),
            mb(self.index_pool.used),
            mb(self.index_pool.capacity()),
            self.materials.len(),
            self.derived.len(),
            self.stage_groups.len(),
            self.counts.materials_gone,
            self.counts.textures_gone,
            self.counts.textures_gone_not_held,
            self.counts.textures_gone_replaced,
            self.counts.geometries_gone,
            self.counts.geometries_gone_not_held,
            self.counts.geometry_orphans
        )
    }

    /// The line of the grow-only buffers in the memory report (M2 of W719): the size of each
    /// and its peak need since the last report. The peaks then start again from the need now.
    pub(crate) fn grow_only_line(&mut self) -> String {
        use crate::gpu::GrowOnly;
        let records_now = ((self.retained_records + self.record_count) * RECORD_SIZE) as u64;
        let (morph_size, morph_peak) = self
            .morphs
            .as_ref()
            .map_or((0, 0), |morphs| (morphs.size_bytes(), morphs.peak_bytes()));
        let line = crate::gpu::grow_only_line(&[
            GrowOnly {
                name: "draw records",
                size: (self.record_capacity * RECORD_SIZE) as u64,
                in_use: None,
                peak_need: self.record_peak.bytes(),
            },
            GrowOnly {
                name: "morph targets",
                size: morph_size,
                in_use: None,
                peak_need: morph_peak,
            },
            GrowOnly {
                name: "game vertices",
                size: self.vertex_pool.capacity(),
                in_use: Some(self.vertex_pool.used),
                peak_need: self.vertex_pool.peak_used.bytes(),
            },
            GrowOnly {
                name: "game indexes",
                size: self.index_pool.capacity(),
                in_use: Some(self.index_pool.used),
                peak_need: self.index_pool.peak_used.bytes(),
            },
        ]);

        self.record_peak.restart(records_now);
        if let Some(morphs) = self.morphs.as_mut() {
            morphs.restart_peak();
        }
        let (vertices_now, indexes_now) = (self.vertex_pool.used, self.index_pool.used);
        self.vertex_pool.peak_used.restart(vertices_now);
        self.index_pool.peak_used.restart(indexes_now);
        line
    }

    /// The line of the game's textures by their larger side in the memory report (M3 of W719):
    /// the textures that the game wrote here, by class, and the rendered textures as one class.
    pub(crate) fn texture_sizes_line(&self) -> String {
        let mut classes = [(0usize, 0u64); 5];
        for (texture, _) in self.texture_objects.values() {
            let class = &mut classes[crate::gpu::texture_class(texture.width(), texture.height())];
            class.0 += 1;
            class.1 += bytes_of(texture);
        }
        let rendered: u64 = self.targets.values().map(|target| bytes_of(&target.texture)).sum();
        crate::gpu::texture_sizes_line(&classes, (self.targets.len(), rendered))
    }

    /// The geometry of a particle system for this frame, from the particles of its shape
    /// record: four vertices for each particle, a quad that faces the camera, as
    /// `NiDX8Renderer::RenderPoints` writes them (the position, the normal 0.3, the
    /// colour, the texture coordinates; 36 bytes). The quads are `(right + up) * radius`
    /// and `(up - right) * radius` from the position, scaled by the size of the particle.
    /// The buffer replaces the one of the last frame under the same key. The corners are made
    /// on the GPU (`particle_quads`).
    pub(crate) fn particles(&mut self, handle: u32, radius: f32, right: [f32; 3], up: [f32; 3], particles: &[u8]) {
        let clock = ticks::Clock::now();
        const STRIDE: usize = 36;
        let count = particles.len() / 20;
        let sum: [f32; 3] = core::array::from_fn(|i| (right[i] + up[i]) * radius);
        let difference: [f32; 3] = core::array::from_fn(|i| (up[i] - right[i]) * radius);
        let index = self.quad_index_buffer(count as u32);
        let device = self.device.clone();
        let quads = self
            .particle_quads
            .get_or_insert_with(|| particle_quads::ParticleQuads::new(&device));
        let (vertex, place) = quads.add(&device, particles, sum, difference);
        self.counts.shape_particles += 1;
        // D3DFVF_XYZ | D3DFVF_NORMAL | D3DFVF_DIFFUSE | D3DFVF_TEX1.
        let geometry = Geometry {
            fvf: 0x152,
            stride: STRIDE as u32,
            game_stride: STRIDE as u32,
            entries: place.indices,
            strips: Vec::new(),
            vertex,
            index,
            vertex_range: None,
            index_range: None,
            base_vertex: place.first_vertex as i32,
            first_index: 0,
            unique: None,
            influence_range: None,
            bones_needed: 0,
            uv: None,
            drawn_in: 0,
            particles: true,
            // The positions come with each record: so does the bound.
            bound: crate::bound::particle_sphere(radius, right, up, particles).map(|sphere| crate::bound::ModelBound {
                sphere,
                spread: 1.0,
                excess: 0.0,
            }),
            morph_sphere: None,
            tangents_used: false,
        };
        self.put_geometry(handle, geometry);
        self.counts.times[TIME_BUFFERS] += clock.elapsed();
    }

    /// The index buffer of the quads, two triangles of four vertices each, for at least
    /// `quads` quads: the game keeps one and it grows to the largest system seen.
    fn quad_index_buffer(&mut self, quads: u32) -> Rc<wgpu::Buffer> {
        if self.quad_indexes.as_ref().is_none_or(|(have, _)| *have < quads) {
            let indexes: Vec<u8> = (0..quads)
                .flat_map(|q| [0u16, 1, 2, 0, 2, 3].map(|i| (q * 4) as u16 + i))
                .flat_map(|i| i.to_le_bytes())
                .collect();
            let buffer = self.device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("quads"),
                contents: &indexes,
                usage: wgpu::BufferUsages::INDEX,
            });
            self.quad_indexes = Some((quads, Rc::new(buffer)));
        }
        self.quad_indexes
            .as_ref()
            .map(|(_, buffer)| buffer.clone())
            .expect("the quad index buffer was just made")
    }

    /// The systems and the particles whose quads the GPU made, when it made any.
    pub(crate) fn particle_quads_made(&self) -> Option<(u64, u64)> {
        self.particle_quads.as_ref().map(|quads| (quads.systems, quads.particles))
    }

    /// The start of a frame for the particle quads made on the GPU.
    pub(crate) fn begin_frame_particles(&mut self) {
        if let Some(quads) = self.particle_quads.as_mut() {
            quads.begin_frame();
        }
    }

    /// The compute passes of the particle systems that wait, into the frame's commands:
    /// before the draws of a run of items.
    pub(crate) fn flush_particles(&mut self) {
        if let Some(quads) = self.particle_quads.as_mut() {
            quads.flush(&self.device, &self.queue, &self.commands);
        }
    }

    pub(crate) fn sampler(&mut self, values: [u32; 5]) -> Rc<wgpu::Sampler> {
        let device = &self.device;
        let anisotropy = self.anisotropy;
        let sampler = self
            .samplers
            .entry(values)
            .or_insert_with(|| Rc::new(device.counted_sampler(&sampler_descriptor(values, anisotropy))));
        sampler.clone()
    }

    /// The pipeline of a draw's key, in the frame's world variant ([`Renderer::set_debug_variant`]).
    /// The variant is set here, where the draw is drawn: a key that the table keeps has none.
    pub(crate) fn pipeline(&mut self, key: PipelineKey) -> Option<Rc<wgpu::RenderPipeline>> {
        self.pipeline_of(PipelineKey {
            debug: self.debug_variant,
            past_far: depth::draws_past_far(key.blend, key.depth),
            ..key
        })
    }

    /// The pipeline of a part of a draw that is not its picture
    /// ([`crate::stage_shaders::StageShaders::part_pipeline`]).
    pub(crate) fn part_pipeline(&mut self, key: PipelineKey) -> Option<Rc<wgpu::RenderPipeline>> {
        self.stage_shaders.part_pipeline(key, &self.maker, &mut self.pipelines)
    }

    /// The main view of the table has a depth pass before it. A debug view shows what each draw
    /// does, so it has none.
    pub(crate) fn depth_pass(&self) -> bool {
        self.debug_variant == 0 && self.has_part_pipelines() && switches().depth_pass
    }

    /// The pipelines of [`Renderer::part_pipeline`] can be made.
    pub(crate) fn has_part_pipelines(&self) -> bool {
        self.stage_shaders.on()
    }

    fn pipeline_of(&mut self, key: PipelineKey) -> Option<Rc<wgpu::RenderPipeline>> {
        // A stage key's own pipeline, or the uber-shader's while it is not made or when it failed.
        if key.stages != 0 {
            if let Some(pipeline) = self.stage_shaders.pipeline(key, &self.maker, &mut self.pipelines) {
                return Some(pipeline);
            }
            return self.pipeline_of(PipelineKey { stages: 0, ..key });
        }
        if let Some(pipeline) = self.pipelines.get(&key) {
            return Some(pipeline.clone());
        }
        // The first draw of a key of the uber set that the thread made (`crate::stage_shaders`).
        if key.debug == 0 {
            if let Some(pipeline) = self.stage_shaders.uber_pipeline(key) {
                let pipeline = Rc::new(pipeline);
                self.pipelines.insert(key, pipeline.clone());
                return Some(pipeline);
            }
        }
        attributes(key.fvf, key.stride)?;
        let _long = crate::LongStep::begin();
        let built = if key.debug == 0 {
            // While the extension may still give another text, a fault waits for the settle
            // between two frames (`Renderer::settle_world_shader`), and no other pipeline of the
            // text is built until then: its draws wait too. Once no other text is left, a failed
            // key is kept as it is, as before W317.
            if self.world.fault.is_some() && !self.world.exhausted {
                return None;
            }
            let (built, error) = self.maker.guarded_build(key, &self.shader, &[], Making::GeneralPipeline);
            if let Some(error) = error {
                if !self.world.exhausted {
                    self.world.fault = Some(error);
                    self.world.fault_key = Some(key);
                    return None;
                }
            }
            built
        } else {
            // A variant without its module draws as normal play.
            let Some(fragment) = self.variant_shader() else {
                return self.pipeline_of(PipelineKey { debug: 0, ..key });
            };
            self.maker.general(key, &fragment)
        };
        let pipeline = Rc::new(built?);
        self.pipelines.insert(key, pipeline.clone());
        // The list keeps the pipelines of the uber-shader of normal play (`crate::stage_shaders`).
        self.stage_shaders.note_uber_made(key);
        Some(pipeline)
    }

    /// The world variant of the frame's debug view ([`crate::debug_lines::world_variant`]). A
    /// change drops the old variant: its module, its pipelines and what the stage shaders keep
    /// of it. So at most one variant exists beside normal play.
    pub(crate) fn set_debug_variant(&mut self, variant: u32) {
        if variant == self.debug_variant {
            return;
        }
        let old = self.debug_variant;
        self.debug_variant = variant;
        self.variant_shader = None;
        let before = self.pipelines.len();
        self.pipelines.retain(|key, _| key.debug == 0);
        self.stage_shaders.set_variant(variant);
        println!(
            "debug view: world variant {variant}; {} pipelines of variant {old} dropped",
            before - self.pipelines.len()
        );
    }

    /// The world shader's module of the frame's variant, made at its first use. None when its
    /// text or its module fails.
    fn variant_shader(&mut self) -> Option<wgpu::ShaderModule> {
        if self.variant_shader.is_none() {
            let variant = self.debug_variant;
            let module = self
                .stage_shaders
                .world_text(variant)
                .and_then(|source| self.maker.module("debug view", source));
            if module.is_some() {
                println!("debug view: the world shader's module of variant {variant} made");
            }
            self.variant_shader = Some(module);
        }
        self.variant_shader.clone().flatten()
    }

    /// A live session makes the stage pipelines away from the frame, on a thread. The thread starts
    /// once the world shader's text has settled ([`Renderer::settle_world_shader`]), so that the
    /// first pipelines of a text are built alone, inside the extension's build marker.
    pub(crate) fn start_stage_shaders(&mut self) {
        self.world.stages_wanted = true;
    }

    /// Starts the thread of the stage pipelines of the text now, when a live session wants it.
    fn start_wanted_stage_shaders(&mut self, extension: Option<&(dyn Extension + '_)>) {
        if self.world.stages_wanted && !self.world.stages_running {
            self.stage_shaders.start(self.maker.clone(), self.samples);
            self.made_levels.start_pipelines(&self.device);
            if self.pbr {
                self.tangent_pass();
            }
            if let Some(state) = extension.and_then(|extension| extension.table_cast_state(&self.device)) {
                self.start_early_casts(state);
            }
            self.world.stages_running = true;
        }
    }

    /// Settles the world shader's text between two frames (W317). A text of the extension holds
    /// when its module, the pipeline of [`crate::stage_shaders::first_world_key`] and the pipeline
    /// of the key that failed (when a key failed) are made with no error; then the extension hears
    /// it ([`Extension::world_shader_held`]). The extension hears of each such build before it
    /// starts ([`Extension::world_shader_building`]).
    ///
    /// A text fails at that test, or later at the pipeline of a key ([`Renderer::pipeline`]). Then
    /// the key that failed is built one time with the extension's built-in text
    /// ([`Extension::built_in_text`]): when it fails with that text too, the fault is no fault of
    /// the code of others, and the text and the key are kept as they are
    /// ([`Extension::world_shader_kept`]). Else the extension gives the next text to try
    /// ([`Extension::shader_fallback`]) until one holds or none is left. A change of the
    /// extension's own ([`Extension::world_shader_changed`]) is tried the same way.
    ///
    /// With no extension, the first call keeps a failed key as it is. Once the text settled, this
    /// costs one call of the extension a frame.
    pub(crate) fn settle_world_shader(&mut self, extension: Option<&mut (dyn Extension + '_)>) {
        let Some(extension) = extension else {
            if !self.world.held {
                self.world.held = true;
                self.world.exhausted = true;
                self.start_wanted_stage_shaders(None);
            }
            return;
        };
        if let Some(text) = extension.world_shader_changed() {
            println!("core mods: the world shader takes the text {} of the extension", text.label);
            self.switch_world_shader(&text);
            self.world.attempt = 0;
            self.world.trial_key = None;
        }
        loop {
            if self.world.fault.is_none() {
                if self.world.held {
                    return;
                }
                extension.world_shader_building(self.world.attempt);
                if let Some((error, key)) = self.hold_test() {
                    self.world.fault = Some(error);
                    self.world.fault_key = Some(key);
                } else {
                    self.world.held = true;
                    extension.world_shader_held(self.world.attempt);
                    // A later fault starts its own walk from the extension's text now.
                    self.world.attempt = 0;
                    self.world.trial_key = None;
                    self.start_wanted_stage_shaders(Some(&*extension));
                    return;
                }
            }
            let Some(error) = self.world.fault.take() else {
                continue;
            };
            let key = self
                .world
                .fault_key
                .take()
                .unwrap_or_else(|| crate::stage_shaders::first_world_key(self.samples));
            if self.world.attempt == 0 {
                self.world.trial_key = Some(key);
                if let Some(probe_error) = self.probe_built_in(&mut *extension, key) {
                    println!(
                        "core mods: the world shader's pipeline failed with the built-in text too ({probe_error}); \
                         no core mod is dropped"
                    );
                    extension.world_shader_kept(&probe_error);
                    self.keep_failed_pipelines();
                    return;
                }
            }
            self.world.attempt += 1;
            match extension.shader_fallback(self.world.attempt, &error) {
                Some(text) => {
                    println!(
                        "core mods: the world shader failed ({error}); it tries the text {}",
                        text.label
                    );
                    self.switch_world_shader(&text);
                }
                None => {
                    println!(
                        "core mods: the world shader failed ({error}); the extension has no other text, so a failed \
                         pipeline is kept as it is"
                    );
                    self.keep_failed_pipelines();
                    return;
                }
            }
        }
    }

    /// No other text is tried: a pipeline that fails is kept as it is, as before W317.
    fn keep_failed_pipelines(&mut self) {
        self.world.exhausted = true;
        self.world.held = true;
        self.world.trial_key = None;
        self.start_wanted_stage_shaders(None);
    }

    /// The error of `key` built one time with the extension's built-in text, or None when it
    /// builds or the extension has no such text. The session's text stays.
    fn probe_built_in(&self, extension: &mut (dyn Extension + '_), key: PipelineKey) -> Option<String> {
        let text = extension.built_in_text()?;
        let source = world_source_of(&text.extension_text(), self.tier);
        let (module, module_error) = world_module(&self.maker.device, &source);
        if module_error.is_some() {
            return module_error;
        }
        let probe = PipelineMaker {
            vertex: module.clone(),
            planted: false,
            ..self.maker.clone()
        };
        probe.guarded_build(key, &module, &[], Making::GeneralPipeline).1
    }

    /// The pipelines of the first key of the world and of the key of the walk, made and kept: None
    /// when they hold, else the error of the device and the key that failed.
    fn hold_test(&mut self) -> Option<(String, PipelineKey)> {
        let first = crate::stage_shaders::first_world_key(self.samples);
        let keys = std::iter::once(first).chain(self.world.trial_key.filter(|key| *key != first));
        for key in keys {
            let (pipeline, error) = self.maker.guarded_build(key, &self.shader, &[], Making::GeneralPipeline);
            if let Some(error) = error {
                return Some((error, key));
            }
            if let Some(pipeline) = pipeline {
                self.pipelines.insert(key, Rc::new(pipeline));
            }
        }
        None
    }

    /// Makes the world shader of `text` and drops every pipeline and stage shader of the text
    /// before: the next draws build theirs from the new module. The fault of the new module, if
    /// any, waits in `self.world.fault` for [`Renderer::settle_world_shader`].
    fn switch_world_shader(&mut self, text: &ShaderText) {
        // The tone mode is a part of the text: the next frame's views and clamps have it too.
        self.tone_at_end = text.tone_at_end;
        let source = world_source_of(&text.extension_text(), self.tier);
        let (shader, fault) = world_module(&self.maker.device, &source);
        self.maker.vertex = shader.clone();
        self.maker.planted = source.contains(crate::CORE_MOD_FAULT_PLANT);
        self.shader = shader;
        self.pipelines.clear();
        self.variant_shader = None;
        let variant = self.debug_variant;
        let before = std::mem::replace(&mut self.stage_shaders, crate::stage_shaders::StageShaders::new(false, ""));
        // The session's last report line has only the new text's counts: this line keeps the old text's.
        println!("world shader switch: the text before: {}", before.report());
        self.stage_shaders = before.switched(&source);
        self.stage_shaders.set_variant(variant);
        // The new thread starts once the new text settles.
        self.world.stages_running = false;
        self.world.fault = fault;
        self.world.fault_key = None;
        self.world.held = false;
        self.world.exhausted = false;
    }

    /// The start of a frame: the stage pipelines that the thread made, and the list's write.
    pub(crate) fn begin_frame_stage_shaders(&mut self) {
        self.stage_shaders.receive(&mut self.pipelines);
        self.stage_shaders.after_frame();
    }

    /// The line of the report on the time of the pipelines' making ([`MakingTimes::report`]).
    pub(crate) fn making_report(&self) -> String {
        self.maker.times.report()
    }
}

/// What a [`PipelineMaker`] makes, for its times.
#[derive(Clone, Copy)]
pub(crate) enum Making {
    /// A fragment module of a stage key or a world variant.
    Module,
    /// The pipeline of a key with a stage key.
    StagePipeline,
    /// A pipeline of the world shader's general text or of a world variant.
    GeneralPipeline,
}

/// The times of the work of a [`PipelineMaker`] and its clones, by what it makes and by thread:
/// the frame's thread, or the thread of the stage pipelines ([`crate::stage_shaders::THREAD_NAME`]).
/// For the gate of W530: on Vulkan, a pipeline whose module declares override constants is
/// written to SPIR-V again for each pipeline.
#[derive(Default)]
pub(crate) struct MakingTimes {
    count: [[AtomicU64; 2]; 3],
    ticks: [[AtomicU64; 2]; 3],
    largest: [[AtomicU64; 2]; 3],
}

impl MakingTimes {
    fn add(&self, making: Making, ticks: u64) {
        let thread = usize::from(std::thread::current().name() == Some(crate::stage_shaders::THREAD_NAME));
        let kind = making as usize;
        self.count[kind][thread].fetch_add(1, Ordering::Relaxed);
        self.ticks[kind][thread].fetch_add(ticks, Ordering::Relaxed);
        self.largest[kind][thread].fetch_max(ticks, Ordering::Relaxed);
    }

    /// "pipeline making, in ms: modules: the frame's thread N (sum S, largest L), the stage thread
    /// ...; stage pipelines: ...; general pipelines: ...".
    pub(crate) fn report(&self) -> String {
        let ms = |ticks: &AtomicU64| ticks::duration(ticks.load(Ordering::Relaxed)).as_secs_f64() * 1000.0;
        let class = |kind: usize, thread: usize| {
            format!(
                "{} (sum {:.3}, largest {:.3})",
                self.count[kind][thread].load(Ordering::Relaxed),
                ms(&self.ticks[kind][thread]),
                ms(&self.largest[kind][thread])
            )
        };
        let kinds: Vec<String> = ["modules", "stage pipelines", "general pipelines"]
            .iter()
            .enumerate()
            .map(|(kind, name)| {
                format!(
                    "{name}: the frame's thread {}, the stage thread {}",
                    class(kind, 0),
                    class(kind, 1)
                )
            })
            .collect();
        format!("pipeline making, in ms: {}", kinds.join("; "))
    }
}

/// The world shader's text with the extension's text, in the form of the device's texture tier.
fn world_source_of(extension_text: &str, tier: request::TextureTier) -> String {
    request::world_shader_source(extension_text, tier)
}

/// The world shader's module, made under [`gpu::guarded`], and its error.
fn world_module(device: &wgpu::Device, source: &str) -> (wgpu::ShaderModule, Option<String>) {
    gpu::guarded(device, || {
        device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shader.wgsl"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        })
    })
}

/// Where the world shader's text stands (W317, [`Renderer::settle_world_shader`]).
#[derive(Default)]
pub(crate) struct WorldShader {
    /// The text of the extension that the world shader has: 0 the text of the start or of the
    /// extension's last change, n the n-th text of [`Extension::shader_fallback`].
    attempt: u32,
    /// The text held, and the extension heard it; or the extension had no other text.
    held: bool,
    /// The first error of the world shader's module or of a pipeline since the last switch.
    fault: Option<String>,
    /// The key of the pipeline of `fault`; None for an error of the module, which the first world
    /// key stands for.
    fault_key: Option<PipelineKey>,
    /// The key whose fault started the walk of the extension's texts: each text of the walk holds
    /// only when this key builds with it too.
    trial_key: Option<PipelineKey>,
    /// The extension had no other text, or the fault is no core mod's: a pipeline that fails is
    /// kept as it is, as before W317.
    exhausted: bool,
    /// A live session wants the thread of the stage pipelines ([`Renderer::start_stage_shaders`]).
    stages_wanted: bool,
    /// The thread of the stage pipelines of the text now runs.
    stages_running: bool,
}

/// The colour format of a [`PipelineKey::target`]: the texture format for a texture of the
/// game, else the scene format.
fn target_format_of(
    target: u32,
    scene_format: wgpu::TextureFormat,
    texture_format: wgpu::TextureFormat,
) -> wgpu::TextureFormat {
    if target == TARGET_TEXTURE {
        texture_format
    } else {
        scene_format
    }
}

/// What a pipeline of the world needs besides its key: the device, the layout, the vertex
/// module and the formats of the targets. A clone goes to the thread of the stage shaders
/// (`crate::stage_shaders`).
#[derive(Clone)]
pub(crate) struct PipelineMaker {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    /// The layout of an opaque cast of the table (no fragment stage): the frame group only, the same
    /// group layout object as the first of `layout`. The opaque cast reads no texture, so a cast
    /// pass that has no alpha cast sets no texture group (W866 4.B).
    cast_layout: wgpu::PipelineLayout,
    /// The layout of an alpha cast: the groups of `layout`, and the immediates of a cast.
    cast_alpha_layout: wgpu::PipelineLayout,
    vertex: wgpu::ShaderModule,
    /// The colour formats of [`TARGET_SCENE`] and [`TARGET_TEXTURE`] ([`Renderer::pass_format`]).
    scene_format: wgpu::TextureFormat,
    texture_format: wgpu::TextureFormat,
    depth_format: wgpu::TextureFormat,
    wireframe: bool,
    /// The world shader's text has [`crate::CORE_MOD_FAULT_PLANT`]: each pipeline names a fragment
    /// entry point that the module lacks, so that it fails at the pipeline as a core mod that
    /// fails in the driver does (W317's test).
    planted: bool,
    /// The pipeline of this key fails in the same way whatever the text, a fault that is no core
    /// mod's. Only the tests of the probe of [`Renderer::settle_world_shader`] set it.
    fault_key: Option<PipelineKey>,
    /// The times of the work of this maker and its clones.
    times: std::sync::Arc<MakingTimes>,
}

impl PipelineMaker {
    /// A fragment module of a stage key or a world variant, or None when the device refuses it.
    /// `label` names the module and starts the line of its error.
    pub(crate) fn module(&self, label: &str, source: &str) -> Option<wgpu::ShaderModule> {
        let clock = ticks::Clock::now();
        let (module, error) = crate::gpu::guarded(&self.device, || {
            self.device.counted_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        });
        self.times.add(Making::Module, clock.elapsed());
        match error {
            None => Some(module),
            Some(error) => {
                println!("{label}: a fragment module failed: {error}");
                None
            }
        }
    }

    /// The pipeline of a key with a fragment module of a stage part and the constants of the key's
    /// facts ([`crate::stage_shaders::StageKey::constants`]), or None when it fails. The list's
    /// pipelines of the uber-shader (`crate::stage_shaders`) come here too, with the general text
    /// and no constants.
    pub(crate) fn make(
        &self,
        key: PipelineKey,
        fragment: &wgpu::ShaderModule,
        constants: &[(&str, f64)],
    ) -> Option<wgpu::RenderPipeline> {
        let making = match key.stages {
            0 => Making::GeneralPipeline,
            _ => Making::StagePipeline,
        };
        match self.guarded_build(key, fragment, constants, making) {
            (pipeline, None) => pipeline,
            (_, Some(error)) => {
                println!("stage shaders: a pipeline failed: {error}");
                None
            }
        }
    }

    /// [`PipelineMaker::build`] under the error scopes of [`crate::gpu::guarded`], its time added
    /// to `making`: the pipeline, or None for a key that has no pipeline, and the error of the
    /// device. A pipeline with an error is invalid: each draw with it fails.
    pub(crate) fn guarded_build(
        &self,
        key: PipelineKey,
        fragment: &wgpu::ShaderModule,
        constants: &[(&str, f64)],
        making: Making,
    ) -> (Option<wgpu::RenderPipeline>, Option<String>) {
        let clock = ticks::Clock::now();
        let built = crate::gpu::guarded(&self.device, || self.build(key, fragment, constants));
        self.times.add(making, clock.elapsed());
        built
    }

    /// The pipeline of a key with a world variant's text, made at its first draw on the frame's
    /// thread. An error goes to the device's handler, as the numbered GPU errors.
    fn general(&self, key: PipelineKey, fragment: &wgpu::ShaderModule) -> Option<wgpu::RenderPipeline> {
        let clock = ticks::Clock::now();
        let pipeline = self.build(key, fragment, &[]);
        self.times.add(Making::GeneralPipeline, clock.elapsed());
        pipeline
    }

    /// The pipeline of a key, with the world shader's `vs` and the `fs` of `fragment`. The
    /// constants go to the fragment stage only: the vertex stage is the general module, which
    /// declares no override (the Architect's section 6.2).
    fn build(
        &self,
        key: PipelineKey,
        fragment: &wgpu::ShaderModule,
        constants: &[(&str, f64)],
    ) -> Option<wgpu::RenderPipeline> {
        let topology = match key.topology {
            1 => wgpu::PrimitiveTopology::PointList,
            2 => wgpu::PrimitiveTopology::LineList,
            3 => wgpu::PrimitiveTopology::LineStrip,
            4 => wgpu::PrimitiveTopology::TriangleList,
            5 => wgpu::PrimitiveTopology::TriangleStrip,
            _ => return None,
        };
        let layout = vertex_attributes(key.fvf, key.stride)?;
        let buffers = vertex_buffers(key.stride, &layout);
        let scene = crate::glow::scene_state(&key);
        // Direct3D culls the faces with this winding. A front face of the game is clockwise
        // [I: the cull values come from the cull table of the render state, ctor 0x6B7D70,
        // by transcription].
        let cull_mode = match key.cull {
            2 => Some(wgpu::Face::Front),
            3 => Some(wgpu::Face::Back),
            _ => None,
        };
        let depth_on = key.depth[0] != 0;
        let pipeline = self.device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("game draw"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.vertex,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology,
                front_face: wgpu::FrontFace::Cw,
                cull_mode,
                polygon_mode: if key.fill == 2 && self.wireframe {
                    wgpu::PolygonMode::Line
                } else {
                    wgpu::PolygonMode::Fill
                },
                unclipped_depth: key.past_far,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: self.depth_format,
                depth_write_enabled: Some(depth_on && key.depth[1] != 0),
                depth_compare: Some(if depth_on {
                    depth::compare(compare(key.depth[2]))
                } else {
                    wgpu::CompareFunction::Always
                }),
                stencil: if key.stencil[0] == 0 {
                    Default::default()
                } else {
                    // Direct3D 8 has one stencil rule for the two sides of a triangle.
                    let face = wgpu::StencilFaceState {
                        compare: compare(key.stencil[4]),
                        fail_op: stencil_operation(key.stencil[1]),
                        depth_fail_op: stencil_operation(key.stencil[2]),
                        pass_op: stencil_operation(key.stencil[3]),
                    };
                    wgpu::StencilState {
                        front: face,
                        back: face,
                        read_mask: key.stencil[5] & 0xFF,
                        write_mask: key.stencil[6] & 0xFF,
                    }
                },
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: key.samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: fragment,
                entry_point: Some(match key.part {
                    DrawPart::DepthSolid => "fs_depth_solid",
                    DrawPart::DepthTested => "fs_depth_tested",
                    DrawPart::NormalSolid => "fs_normal_solid",
                    DrawPart::NormalTested => "fs_normal_tested",
                    DrawPart::Picture if self.planted || self.fault_key == Some(key) => "fs_core_mod_fault_plant",
                    DrawPart::Picture => scene.entry.name(key.past_far),
                }),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: match key.part {
                        DrawPart::NormalSolid | DrawPart::NormalTested => crate::normal_pass::FORMAT,
                        _ => target_format_of(key.target, self.scene_format, self.texture_format),
                    },
                    blend: scene.blend,
                    write_mask: scene.write,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Some(pipeline)
    }

    /// The pipeline of a cast of the table into the extension's shadow map (W437): `vs_cast`, and
    /// `fs_cast_alpha` of `fragment` (the general module) for an alpha cast, no fragment stage for
    /// another; the depth only. The draw's vertex layout and
    /// face cull; the depth test and write as the extension's own casters have them (less or
    /// equal), with no stencil and no blend. An opaque cast takes `cast_layout`, an alpha cast
    /// `cast_alpha_layout`. None for a vertex layout that has no pipeline.
    pub(crate) fn build_cast(&self, key: CastPipelineKey, fragment: &wgpu::ShaderModule) -> Option<wgpu::RenderPipeline> {
        let topology = match key.topology {
            4 => wgpu::PrimitiveTopology::TriangleList,
            5 => wgpu::PrimitiveTopology::TriangleStrip,
            _ => return None,
        };
        let layout = vertex_attributes(key.fvf, key.stride)?;
        let buffers = vertex_buffers(key.stride, &layout);
        let cull_mode = match key.cull {
            2 => Some(wgpu::Face::Front),
            3 => Some(wgpu::Face::Back),
            _ => None,
        };
        let pipeline = self.device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("table cast"),
            layout: Some(if key.alpha {
                &self.cast_alpha_layout
            } else {
                &self.cast_layout
            }),
            vertex: wgpu::VertexState {
                module: &self.vertex,
                entry_point: Some("vs_cast"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology,
                front_face: wgpu::FrontFace::Cw,
                cull_mode,
                unclipped_depth: key.unclipped,
                ..Default::default()
            },
            // The extension's depth bias: wgpu takes one only on a pipeline of triangles, and a
            // cast has no other topology (above).
            depth_stencil: Some(wgpu::DepthStencilState {
                format: key.depth,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: key.bias,
            }),
            multisample: wgpu::MultisampleState::default(),
            // A pass of the depth only: no fragment stage for a cast with no alpha test, and the
            // alpha test with no output for one with it.
            fragment: key.alpha.then_some(wgpu::FragmentState {
                module: fragment,
                entry_point: Some("fs_cast_alpha"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        Some(pipeline)
    }
}

/// The vertex attributes of a world pipeline, by buffer: the mesh (by the draw's FVF), the
/// buffer of defaults, and the instances. None for an FVF that has no layout.
fn vertex_attributes(fvf: u32, stride: u32) -> Option<[Vec<wgpu::VertexAttribute>; 3]> {
    let present = attributes(fvf, stride)?;
    let from_vertex: Vec<wgpu::VertexAttribute> = present
        .iter()
        .map(|a| wgpu::VertexAttribute {
            format: a.format,
            offset: a.offset,
            shader_location: a.location,
        })
        .collect();
    // An input that the vertex does not have comes from a buffer of zeros. A zero tangent
    // is no tangent: the PBR draw takes the frame of the gradients (W767).
    let tangent = (crate::tangents::TANGENT_LOCATION, wgpu::VertexFormat::Snorm8x4);
    let from_defaults: Vec<wgpu::VertexAttribute> = (0..INPUT_FORMATS.len() as u32)
        .map(|location| (location, INPUT_FORMATS[location as usize]))
        .chain([tangent])
        .filter(|(location, _)| !present.iter().any(|a| a.location == *location))
        .map(|(location, format)| wgpu::VertexAttribute {
            format,
            offset: 0,
            shader_location: location,
        })
        .collect();
    // The world matrix of an instance: four columns at the locations 9 to 12; the
    // record of the draw at 13.
    let mut from_instances: Vec<wgpu::VertexAttribute> = (0..4)
        .map(|column| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: column as u64 * 16,
            shader_location: 9 + column,
        })
        .collect();
    from_instances.push(wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Uint32x2,
        offset: 64,
        shader_location: 13,
    });
    Some([from_vertex, from_defaults, from_instances])
}

/// The three vertex buffers of a world pipeline with the attributes of [`vertex_attributes`].
fn vertex_buffers(stride: u32, attributes: &[Vec<wgpu::VertexAttribute>; 3]) -> [Option<wgpu::VertexBufferLayout<'_>>; 3] {
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: stride as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes[0],
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: 64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &attributes[1],
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: INSTANCE_SIZE as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &attributes[2],
        }),
    ]
}

/// The bytes of a 2D texture or texture array as its format packs them: each level of each
/// layer in whole blocks, for each sample. 0 for a format with no one block size (a depth with
/// a stencil).
pub(crate) fn texture_bytes(
    width: u32,
    height: u32,
    layers: u32,
    levels: u32,
    samples: u32,
    format: wgpu::TextureFormat,
) -> u64 {
    let Some(block_bytes) = format.block_copy_size(None) else {
        return 0;
    };
    let (block_width, block_height) = format.block_dimensions();
    let level_bytes = |level: u32| {
        let blocks_across = (width >> level).max(1).div_ceil(block_width) as u64;
        let blocks_down = (height >> level).max(1).div_ceil(block_height) as u64;
        blocks_across * blocks_down * block_bytes as u64
    };
    (0..levels).map(level_bytes).sum::<u64>() * layers as u64 * samples as u64
}

/// The view of level 0 of a texture with made levels, until its levels are made (`made_levels`).
fn level_zero_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.counted_view(&wgpu::TextureViewDescriptor {
        base_mip_level: 0,
        mip_level_count: Some(1),
        ..Default::default()
    })
}

/// The bytes of a texture of the helper ([`texture_bytes`]).
fn bytes_of(texture: &wgpu::Texture) -> u64 {
    let size = texture.size();
    texture_bytes(
        size.width,
        size.height,
        size.depth_or_array_layers,
        texture.mip_level_count(),
        texture.sample_count(),
        texture.format(),
    )
}

/// The sampler of a game's sampler state `values` (address u, address v, magnify, minify, mip
/// filter, as D3DTEXF values) at MGE XE's anisotropy.
fn sampler_descriptor(values: [u32; 5], anisotropy: u16) -> wgpu::SamplerDescriptor<'static> {
    // D3DTEXF_NONE is 0: a texture without levels in use keeps its filter.
    let forced = anisotropy > 1
        && filter(values[2]) == wgpu::FilterMode::Linear
        && filter(values[3]) == wgpu::FilterMode::Linear
        && known(values[4], 0) != 0;
    let linear_levels = filter(values[4]) == wgpu::FilterMode::Linear || forced;
    wgpu::SamplerDescriptor {
        address_mode_u: address(values[0]),
        address_mode_v: address(values[1]),
        // MGE XE gives each texture that the game filters its anisotropic filter, with a linear
        // filter between the levels. wgpu wants all filters linear for that.
        anisotropy_clamp: if forced { anisotropy } else { 1 },
        // D3DTEXF_NONE for the filter between levels: Direct3D reads the first level only.
        lod_max_clamp: if known(values[4], 0) == 0 { 0.0 } else { 32.0 },
        mag_filter: filter(values[2]),
        min_filter: filter(values[3]),
        mipmap_filter: if linear_levels {
            wgpu::MipmapFilterMode::Linear
        } else {
            wgpu::MipmapFilterMode::Nearest
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod sampler_tests {
    use super::sampler_descriptor;

    /// The game's trilinear state (wrap, wrap, linear, linear, linear; the filter mode TRILERP of
    /// the engine's table, IDA 0x6BA840) at anisotropy 16: anisotropic, linear between levels.
    #[test]
    fn the_trilinear_state_reads_between_the_levels() {
        let trilinear = [1, 1, 2, 2, 2];
        let usual = sampler_descriptor(trilinear, 16);
        assert_eq!(usual.mipmap_filter, wgpu::MipmapFilterMode::Linear);
        assert_eq!(usual.anisotropy_clamp, 16);
        // At anisotropy 1 (a replay with --anisotropy 1, or with no mgeXE.toml) the game's linear
        // filter between levels.
        assert_eq!(sampler_descriptor(trilinear, 1).mipmap_filter, wgpu::MipmapFilterMode::Linear);
        // D3DTEXF_NONE between levels keeps level 0 only.
        assert_eq!(sampler_descriptor([1, 1, 2, 2, 0], 16).lod_max_clamp, 0.0);
    }
}

/// The changes of the texture arrays that drop their groups ([`Renderer::forget_array_groups`]),
/// by their names in the count of the GPU objects.
pub(crate) mod array_change {
    pub(crate) const LAID_OUT: &str = "the texture arrays laid out";
    pub(crate) const TEXTURE_REPLACED: &str = "a texture of the arrays replaced";
    pub(crate) const TEXTURE_IN: &str = "a texture into the arrays";
    pub(crate) const SAMPLER_IN: &str = "a sampler state into the arrays";
    pub(crate) const TEXTURE_OUT: &str = "a texture out of the arrays";
    pub(crate) const PINNED_IN: &str = "a pinned texture into the arrays";
    pub(crate) const PINNED_OUT: &str = "a pinned texture out of the arrays";
    pub(crate) const PINNED_SAMPLER_IN: &str = "a pinned sampler state into the arrays";
}

#[cfg(test)]
mod frame_parts_tests {
    use super::{pair_span, parts_sum, take_staging, TIMING_PARTS, TIMING_QUERIES, TIMING_STAGING};

    /// The span from the first stamp to the last, as the frame's own pair gives it.
    fn span_of(parts: &[(u64, u64)]) -> u64 {
        pair_span(parts.first().map_or(0, |p| p.0), parts.last().map_or(0, |p| p.1))
    }

    #[test]
    fn the_sum_of_the_parts_leaves_out_the_waits_between_them() {
        // One part: the sum is the old span (a frame before a4cf9fa, or a steady frame now).
        let one = [(1000, 3000)];
        assert_eq!(parts_sum(one), 2000);
        assert_eq!(parts_sum(one), span_of(&one));
        // Two parts with a wait of 5000 steps between them: the span holds it, the sum not.
        let two = [(1000, 3000), (8000, 8500)];
        assert_eq!(parts_sum(two), 2500);
        assert_eq!(span_of(&two), 7500);
        // A stamp of 0 (a pair the frame did not write) or an end not after its begin gives 0.
        let broken = [(0, 500), (1000, 900), (2000, 2600)];
        assert_eq!(parts_sum(broken), 600);
        // Many parts, as a replay's start (about 50 submits): the sum is the parts' work.
        let start: Vec<(u64, u64)> = (0..50u64).map(|i| (10_000 + i * 7000, 10_000 + i * 7000 + 100)).collect();
        assert_eq!(parts_sum(start.iter().copied()), 5000);
        assert_eq!(span_of(&start), 343_100);
        // The overflow case: the last pair stays open to the frame's end, so it holds the waits
        // after it; still no more than the span.
        let overflow = [(1000, 2000), (3000, 9000)];
        assert_eq!(parts_sum(overflow), 7000);
        // Verdict 759 5.1 (c): the sum is never above the span, in each case.
        for parts in [&one[..], &two[..], &start[..], &overflow[..]] {
            assert!(parts_sum(parts.iter().copied()) <= span_of(parts), "{parts:?}");
        }
    }

    #[test]
    fn the_query_set_has_room_for_the_parts() {
        // 2 * (126 + 1 + 96 + 256) = 958, below wgpu's limit for a set (QUERY_SET_MAX_QUERIES).
        assert_eq!(TIMING_QUERIES, 958);
        assert!(TIMING_QUERIES <= wgpu::QUERY_SET_MAX_QUERIES);
        assert_eq!(TIMING_PARTS, 256);
    }

    #[test]
    fn a_frame_with_no_free_staging_buffer_is_counted_as_not_timed() {
        // A ring of three, as before W847: the fourth frame before a map finds none free.
        let mut busy = [false; 3];
        let mut untimed = 0;
        for slot in 0..3 {
            assert_eq!(take_staging(&mut busy, &mut untimed), Some(slot));
        }
        assert_eq!(take_staging(&mut busy, &mut untimed), None);
        assert_eq!(take_staging(&mut busy, &mut untimed), None);
        assert_eq!(untimed, 2);
        // A map that finished frees its buffer for the next frame.
        busy[1] = false;
        assert_eq!(take_staging(&mut busy, &mut untimed), Some(1));
        assert_eq!(untimed, 2);
        // The ring of W847: eight frames in flight before a frame goes untimed.
        let mut busy = [false; TIMING_STAGING];
        let mut untimed = 0;
        for _ in 0..TIMING_STAGING {
            assert!(take_staging(&mut busy, &mut untimed).is_some());
        }
        assert_eq!(untimed, 0);
        assert_eq!(TIMING_STAGING, 8);
    }
}

#[cfg(test)]
mod array_change_tests {
    use super::*;

    /// A sampler state new to the arrays drops their groups and marks the frame as changed. The
    /// null: the same state again has its slot, and marks nothing. Needs a GPU, and no other
    /// test that notes changes at the same time:
    /// `cargo test -p nirender-host -- --ignored sampler_state --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_sampler_state_new_to_the_arrays_marks_its_frame_as_changed() {
        let (mut renderer, _) = Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        assert_ne!(renderer.tier, request::TextureTier::C, "tier C has no texture arrays");
        renderer.begin_frame_arrays();
        crate::objects::take_noted_change();

        let states = material::sampler_states(1, 1);
        let slot = renderer.frame_sampler_slot(states);
        assert_eq!(crate::objects::take_noted_change(), Some(array_change::SAMPLER_IN));

        assert_eq!(renderer.frame_sampler_slot(states), slot);
        assert_eq!(crate::objects::take_noted_change(), None);
    }
}

#[cfg(test)]
mod world_fallback_tests {
    use super::*;

    /// An extension with a list of fallback texts and a built-in text, which notes what the
    /// renderer asked and heard.
    #[derive(Default)]
    struct Texts {
        fallbacks: Vec<ShaderText>,
        built_in: Option<ShaderText>,
        changed: Option<ShaderText>,
        asked: Vec<u32>,
        building: Vec<u32>,
        held: Vec<u32>,
        kept: Vec<String>,
    }

    impl Extension for Texts {
        fn before_world(&mut self, _: &SceneView, _: &mut wgpu::RenderPass<'static>, _: &mut dyn Replay) -> bool {
            false
        }

        fn world_shader_changed(&mut self) -> Option<ShaderText> {
            self.changed.take()
        }

        fn shader_fallback(&mut self, attempt: u32, _error: &str) -> Option<ShaderText> {
            self.asked.push(attempt);
            self.fallbacks.get(attempt as usize - 1).cloned()
        }

        fn world_shader_held(&mut self, attempt: u32) {
            self.held.push(attempt);
        }

        fn world_shader_building(&mut self, attempt: u32) {
            self.building.push(attempt);
        }

        fn built_in_text(&mut self) -> Option<ShaderText> {
            self.built_in.clone()
        }

        fn world_shader_kept(&mut self, error: &str) {
            self.kept.push(error.to_string());
        }
    }

    /// A text with the plant: each of its world pipelines fails on the device.
    fn planted(label: &str) -> ShaderText {
        ShaderText {
            sky: Some(CORE_MOD_FAULT_PLANT.to_string()),
            draw: None,
            label: label.to_string(),
            tone_at_end: false,
        }
    }

    fn plain(label: &str) -> ShaderText {
        ShaderText {
            label: label.to_string(),
            ..ShaderText::default()
        }
    }

    fn renderer_of(text: &ShaderText) -> Renderer {
        let (renderer, _) = Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            text.extension_text(),
            0,
            1,
        )
        .expect("a device");
        renderer
    }

    /// The plant fails a pipeline with an error of the device that the guard takes; the null: the
    /// same text without the plant makes the pipeline. Needs a GPU:
    /// `cargo test -p nirender-host -- --ignored world_fallback --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_the_guard_takes_a_failed_world_pipeline() {
        let failed = renderer_of(&planted("planted")).hold_test();
        assert!(
            failed
                .as_ref()
                .is_some_and(|(error, _)| error.contains("fs_core_mod_fault_plant")),
            "{failed:?}"
        );
        assert_eq!(renderer_of(&plain("plain")).hold_test(), None);
    }

    /// A text holds only when the key that started the walk builds with it too. The null: with no
    /// key of a walk, the same renderer holds on the first world key.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_a_text_holds_only_when_the_key_of_the_walk_builds() {
        let mut renderer = renderer_of(&plain("plain"));
        let first = crate::stage_shaders::first_world_key(renderer.samples);
        let other = PipelineKey { color_write: 0, ..first };
        renderer.maker.fault_key = Some(other);
        assert_eq!(renderer.hold_test(), None);
        renderer.world.trial_key = Some(other);
        assert!(renderer.hold_test().is_some_and(|(_, key)| key == other));
    }

    /// A key that fails with the built-in text too is no core mod's fault: the extension hears it,
    /// no text is asked for, and the failed key is kept. The null: the same plant of a text (a
    /// core mod's fault) passes the probe, and the walk drops the text.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_a_fault_of_the_built_in_text_too_drops_nothing() {
        let mut renderer = renderer_of(&plain("start"));
        let first = crate::stage_shaders::first_world_key(renderer.samples);
        renderer.maker.fault_key = Some(first);
        let mut extension = Texts {
            fallbacks: vec![plain("without A")],
            built_in: Some(plain("built in")),
            ..Texts::default()
        };
        renderer.settle_world_shader(Some(&mut extension));
        assert_eq!((extension.asked.as_slice(), extension.held.as_slice()), (&[][..], &[][..]));
        assert_eq!(extension.kept.len(), 1, "{:?}", extension.kept);
        assert!(renderer.world.exhausted && renderer.world.held);
        assert!(renderer.pipeline(first).is_some(), "the failed pipeline is kept");

        let mut renderer = renderer_of(&planted("start"));
        let mut extension = Texts {
            fallbacks: vec![plain("without A")],
            built_in: Some(plain("built in")),
            ..Texts::default()
        };
        renderer.settle_world_shader(Some(&mut extension));
        assert_eq!((extension.asked.as_slice(), extension.held.as_slice()), (&[1][..], &[1][..]));
        assert!(extension.kept.is_empty());
    }

    /// While a fault waits for the settle, no other world pipeline is built: the fault keeps the
    /// key of the first build that failed. The null: after the settle the other key builds.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_no_pipeline_is_built_while_a_fault_waits() {
        let mut renderer = renderer_of(&planted("start"));
        let first = crate::stage_shaders::first_world_key(renderer.samples);
        let other = PipelineKey { color_write: 0, ..first };
        assert!(renderer.pipeline(first).is_none());
        assert!(renderer.pipeline(other).is_none());
        assert_eq!(renderer.world.fault_key, Some(first));
        let mut extension = Texts {
            fallbacks: vec![plain("all built in")],
            ..Texts::default()
        };
        renderer.settle_world_shader(Some(&mut extension));
        assert!(renderer.pipeline(other).is_some());
    }

    /// The text that an extension changes to brings its tone mode, between two frames. The null:
    /// a settle without a change keeps the mode.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_a_changed_text_brings_its_tone_mode() {
        let mut renderer = renderer_of(&plain("start"));
        let mut extension = Texts::default();
        renderer.settle_world_shader(Some(&mut extension));
        assert!(!renderer.tone_at_end);
        for tone_at_end in [true, false] {
            extension.changed = Some(ShaderText {
                tone_at_end,
                ..plain("of the tone")
            });
            renderer.settle_world_shader(Some(&mut extension));
            assert_eq!(renderer.tone_at_end, tone_at_end);
            assert!(renderer.world.held && !renderer.world.exhausted);
            renderer.settle_world_shader(Some(&mut extension));
            assert_eq!(renderer.tone_at_end, tone_at_end);
        }
    }

    /// With no extension the first settle keeps a failed key as it is, as before W317.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_with_no_extension_keeps_the_failed_pipeline() {
        let mut renderer = renderer_of(&planted("start"));
        renderer.settle_world_shader(None);
        assert!(renderer.world.exhausted && renderer.world.held);
        let first = crate::stage_shaders::first_world_key(renderer.samples);
        assert!(renderer.pipeline(first).is_some(), "the failed pipeline is kept");
        assert!(renderer.pipelines.contains_key(&first));
    }

    /// A text that fails gives way to the extension's next ones until one holds; the extension
    /// hears which. The null: a text that holds asks for none.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_tries_the_texts_until_one_holds() {
        let mut renderer = renderer_of(&planted("start"));
        let mut extension = Texts {
            fallbacks: vec![planted("without A"), plain("without B"), plain("all built in")],
            ..Texts::default()
        };
        renderer.settle_world_shader(Some(&mut extension));
        assert_eq!(
            (extension.asked.as_slice(), extension.held.as_slice()),
            (&[1, 2][..], &[2][..])
        );
        assert_eq!(extension.building, [0, 1, 2]);
        assert!(renderer.world.held && !renderer.world.exhausted && !renderer.maker.planted);
        // A later fault starts its own walk.
        assert_eq!(renderer.world.attempt, 0);
        let key = crate::stage_shaders::first_world_key(renderer.samples);
        assert!(renderer.pipelines.contains_key(&key));
        // A settled text costs nothing more.
        renderer.settle_world_shader(Some(&mut extension));
        assert_eq!(extension.asked, [1, 2]);

        let mut renderer = renderer_of(&plain("start"));
        let mut extension = Texts::default();
        renderer.settle_world_shader(Some(&mut extension));
        assert_eq!((extension.asked.as_slice(), extension.held.as_slice()), (&[][..], &[0][..]));
    }

    /// With no text left, the renderer keeps a failed pipeline as before W317 and asks no more.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_with_no_text_left_keeps_the_failed_pipeline() {
        let mut renderer = renderer_of(&planted("start"));
        let mut extension = Texts::default();
        renderer.settle_world_shader(Some(&mut extension));
        assert_eq!((extension.asked.as_slice(), extension.held.as_slice()), (&[1][..], &[][..]));
        assert!(renderer.world.exhausted && renderer.world.held);
        let key = crate::stage_shaders::first_world_key(renderer.samples);
        assert!(renderer.pipeline(key).is_some(), "the failed pipeline is kept");
        renderer.settle_world_shader(Some(&mut extension));
        assert_eq!(extension.asked, [1]);
    }

    /// A key that fails while the extension may still give a text draws nothing and waits for the
    /// next frame's switch.
    #[test]
    #[ignore = "needs a GPU"]
    fn world_fallback_a_failed_key_waits_for_the_switch() {
        let mut renderer = renderer_of(&planted("start"));
        let key = crate::stage_shaders::first_world_key(renderer.samples);
        assert!(renderer.pipeline(key).is_none());
        assert!(renderer.world.fault.is_some());
        let mut extension = Texts {
            fallbacks: vec![plain("all built in")],
            ..Texts::default()
        };
        renderer.settle_world_shader(Some(&mut extension));
        assert_eq!(extension.held, [1]);
        assert!(renderer.pipeline(key).is_some());
    }

    #[test]
    fn the_text_of_an_extension_without_functions_is_the_plain_text() {
        // The plain text has the line of the mode "mge" (W766 commit 6) and no function: the world
        // shader gives each hook its default (`world_hooks::HOOKS`).
        let mge = crate::extension::tone_at_end_wgsl(false);
        assert_eq!(ShaderText::default().extension_text(), format!("{mge}\n\n"));
        assert_eq!(
            crate::extension::extension_shaders(None),
            ShaderText::default().extension_text()
        );
        let world = request::world_shader_source(&ShaderText::default().extension_text(), request::TextureTier::A);
        assert!(world.ends_with(&crate::world_hooks::missing_defaults("")));
    }
}

#[cfg(test)]
mod held_tests {
    use super::texture_bytes;
    use crate::wgpu::TextureFormat;

    #[test]
    fn held_bytes_of_a_plain_texture_with_its_levels() {
        // 4x4 RGBA8: 64 bytes, then 2x2 16 and 1x1 4.
        assert_eq!(texture_bytes(4, 4, 1, 3, 1, TextureFormat::Rgba8Unorm), 84);
    }

    #[test]
    fn held_bytes_of_a_block_format_count_whole_blocks() {
        // BC1: 8 bytes a 4x4 block. 8x8 is 4 blocks, 4x4 one, and 2x2 and 1x1 one each.
        assert_eq!(texture_bytes(8, 8, 1, 4, 1, TextureFormat::Bc1RgbaUnorm), 32 + 8 + 8 + 8);
        // BC7: 16 bytes a block; a 6x6 texture takes 2x2 blocks.
        assert_eq!(texture_bytes(6, 6, 1, 1, 1, TextureFormat::Bc7RgbaUnorm), 64);
    }

    #[test]
    fn held_bytes_of_layers_and_samples() {
        assert_eq!(texture_bytes(4, 4, 6, 1, 1, TextureFormat::Rgba8Unorm), 6 * 64);
        assert_eq!(texture_bytes(4, 4, 1, 1, 4, TextureFormat::Rgba8Unorm), 4 * 64);
    }

    #[test]
    fn held_bytes_of_a_depth_with_a_stencil_are_none() {
        assert_eq!(texture_bytes(4, 4, 1, 1, 1, TextureFormat::Depth24PlusStencil8), 0);
    }
}

#[cfg(test)]
mod making_tests {
    use super::{Making, MakingTimes};

    /// Each time goes to its kind and thread: the thread of the stage pipelines by its name, any
    /// other thread is the frame's. The null: a thread with another name counts as the frame's.
    #[test]
    fn a_time_goes_to_its_kind_and_thread() {
        let times = std::sync::Arc::new(MakingTimes::default());
        times.add(Making::GeneralPipeline, 5);
        for name in [crate::stage_shaders::THREAD_NAME, "another thread"] {
            let shared = times.clone();
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || shared.add(Making::StagePipeline, 7))
                .unwrap()
                .join()
                .unwrap();
        }
        let line = times.report();
        assert!(
            line.starts_with(
                "pipeline making, in ms: modules: the frame's thread 0 (sum 0.000, largest 0.000), the stage thread 0 "
            ),
            "{line}"
        );
        assert!(line.contains("; stage pipelines: the frame's thread 1 ("), "{line}");
        assert!(line.contains("), the stage thread 1 ("), "{line}");
        assert!(line.contains("; general pipelines: the frame's thread 1 ("), "{line}");
        assert!(line.ends_with("), the stage thread 0 (sum 0.000, largest 0.000)"), "{line}");
    }
}

#[cfg(test)]
mod link_decode_tests {
    use super::*;

    const DXT1: u32 = 0x3154_5844;

    /// The bytes of level 0 of a DXT1 texture of this size.
    fn level_bytes(width: u32, height: u32) -> usize {
        width.div_ceil(4) as usize * height.div_ceil(4) as usize * 8
    }

    /// A TEXTURE record of the link with one DXT1 level of zero bytes.
    fn texture_record(handle: u32, width: u32, height: u32) -> Vec<u8> {
        let size = level_bytes(width, height) as u32;
        let words = [handle, 0, width, height, 1, DXT1, 0, 0, 0, 0, size, width, height];
        let mut data: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        data.resize(data.len() + size as usize, 0);
        data
    }

    /// A TEXTURE_UPDATE record of level 0 with zero bytes.
    fn update_record(handle: u32, width: u32, height: u32) -> Vec<u8> {
        let size = level_bytes(width, height) as u32;
        let words = [handle, 0, width, height, DXT1, size];
        let mut data: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        data.resize(data.len() + size as usize, 0);
        data
    }

    fn renderer() -> Renderer {
        let (renderer, _) = Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        renderer
    }

    /// Sends the update and gives the validation error of the device, if there is one.
    fn update(renderer: &mut Renderer, handle: u32, width: u32, height: u32) -> Option<wgpu::Error> {
        let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
        renderer.texture_update(&update_record(handle, width, height));
        pollster::block_on(scope.pop())
    }

    /// A link texture that this program decodes is marked, so that its update is decoded too and
    /// is not lost. The null: without the mark, the update goes as DXT1 blocks into the decoded
    /// texture and the mark check fails. Needs a GPU:
    /// `cargo test -p nirender-host -- --ignored link_decode --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn link_decode_an_update_of_a_decoded_link_texture_is_decoded() {
        let mut renderer = renderer();
        renderer.texture(&texture_record(7, 6, 6));
        assert!(renderer.decoded.contains(&7), "the 6 x 6 DXT1 texture has no decode mark");
        let error = update(&mut renderer, 7, 6, 6);
        assert!(error.is_none(), "{error:?}");
        assert_eq!(
            (renderer.counts.texture_updates, renderer.counts.texture_updates_lost),
            (1, 0)
        );
    }

    /// The same handle made again with a size that the GPU takes as blocks loses its mark, so its
    /// update goes as blocks.
    #[test]
    #[ignore = "needs a GPU"]
    fn link_decode_a_handle_made_again_as_blocks_loses_its_mark() {
        let mut renderer = renderer();
        renderer.texture(&texture_record(7, 6, 6));
        renderer.texture(&texture_record(7, 8, 8));
        assert!(!renderer.decoded.contains(&7), "the 8 x 8 DXT1 texture keeps the decode mark");
        let error = update(&mut renderer, 7, 8, 8);
        assert!(error.is_none(), "{error:?}");
        assert_eq!(
            (renderer.counts.texture_updates, renderer.counts.texture_updates_lost),
            (1, 0)
        );
    }
}

#[cfg(test)]
mod timing_gpu_tests {
    use super::*;

    /// A full ring of stamps (W847): the frame waits for the GPU and is timed, the wait is
    /// counted, and the drain reads every buffer. The test holds the reads of frames 1 to 8 away
    /// from the ring (it takes its receiver), so that all buffers stay busy. Needs a GPU with time
    /// stamps: `cargo test -p nirender-host -- --ignored a_full_ring --test-threads=1`.
    #[test]
    #[ignore]
    fn a_full_ring_waits_for_the_gpu_and_times_the_frame() {
        let (renderer, _) = Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        let mut timing = timing_of(&renderer.device, &renderer.queue).expect("an adapter with time stamps");
        let mut counts = Counts::default();
        let frame = |timing: &mut Timing, counts: &mut Counts| {
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            timing.begin(&mut encoder);
            let slot = timing.end(&renderer.device, &mut encoder, counts);
            renderer.queue.submit([encoder.finish()]);
            if let Some(slot) = slot {
                timing.map(slot);
            }
            slot
        };

        // Frames 1 to 8 with the reads held: each takes a buffer, and the ring is full.
        let (_, held) = std::sync::mpsc::channel();
        let ready = std::mem::replace(&mut timing.ready, held);
        for _ in 0..TIMING_STAGING {
            assert!(frame(&mut timing, &mut counts).is_some());
        }
        assert!(!timing.busy.contains(&false));
        assert_eq!(counts.gpu_ring_waits, 0);

        // Frame 9 with the reads given back: it waits, reads the 8 frames and is timed.
        timing.ready = ready;
        assert!(frame(&mut timing, &mut counts).is_some());
        assert_eq!(counts.gpu_ring_waits, 1);
        assert_eq!(counts.gpu_untimed, 0);
        assert_eq!(counts.gpu_frames, TIMING_STAGING as u32);

        // The drain reads frame 9, and every buffer is free.
        timing.drain(&renderer.device, &mut counts);
        assert_eq!(counts.gpu_frames, TIMING_STAGING as u32 + 1);
        assert!(!timing.busy.contains(&true));
    }
}

/// The levels that the helper makes for one-level block textures (`made_levels`; the design
/// "mip levels made on the GPU for one-level textures" v1, section 6). Each test makes a texture
/// of flat 4 x 4 blocks in a checker of two colours, makes its levels, reads each level back,
/// and compares it with the filter on the CPU (`made_levels::shrink_texel`). The checker gives
/// levels that the block formats hold without a loss: two colours in a block, then one. Needs a
/// GPU: `cargo test -p nirender-host --release -- --ignored made_levels_gpu --test-threads=1
/// --nocapture` (the GPU times of the budget print).
#[cfg(test)]
mod made_levels_gpu_tests {
    use super::*;
    use crate::made_levels::{self, Role};

    const DXT1: u32 = 0x3154_5844;
    const DXT3: u32 = 0x3354_5844;
    const DXT5: u32 = 0x3554_5844;

    /// A colour of 5, 6 and 5 bits, and an alpha of 8 bits: the two colours of the checker.
    #[derive(Clone, Copy)]
    struct Texel {
        rgb565: u16,
        alpha: u8,
    }

    /// Red 25 of 31, green 10 of 63, blue 11 of 31; alpha 255.
    const FIRST: Texel = Texel {
        rgb565: (25 << 11) | (10 << 5) | 11,
        alpha: 255,
    };
    /// Red 3 of 31, green 45 of 63, blue 7 of 31; alpha 68 (4 of 15 in DXT3).
    const SECOND: Texel = Texel {
        rgb565: (3 << 11) | (45 << 5) | 7,
        alpha: 68,
    };

    /// The flat block of a texel in a format.
    fn flat_block(d3d_format: u32, texel: Texel) -> Vec<u8> {
        let mut block = Vec::new();
        match d3d_format {
            DXT3 => block.extend(std::iter::repeat_n(texel.alpha >> 4 | (texel.alpha >> 4) << 4, 8)),
            DXT5 => block.extend([texel.alpha, texel.alpha, 0, 0, 0, 0, 0, 0]),
            _ => {}
        }
        block.extend(texel.rgb565.to_le_bytes());
        block.extend(texel.rgb565.to_le_bytes());
        block.extend([0, 0, 0, 0]);
        block
    }

    /// The blocks of level 0: a checker of 4 x 4 blocks of the two colours.
    fn checker(d3d_format: u32, width: u32, height: u32) -> Vec<u8> {
        let (first, second) = (flat_block(d3d_format, FIRST), flat_block(d3d_format, SECOND));
        let mut blocks = Vec::new();
        for y in 0..height / 4 {
            for x in 0..width / 4 {
                blocks.extend(if (x + y) % 2 == 0 { &first } else { &second });
            }
        }
        blocks
    }

    /// A TEXTURE record of the link: one level of these blocks.
    fn record(handle: u32, flags: u32, width: u32, height: u32, d3d_format: u32, blocks: &[u8]) -> Vec<u8> {
        let size = blocks.len() as u32;
        let words = [handle, flags, width, height, 1, d3d_format, 0, 0, 0, 0, size, width, height];
        let mut data: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        data.extend_from_slice(blocks);
        data
    }

    /// A TEXTURE_UPDATE record of level 0 with these blocks.
    fn update_record(handle: u32, width: u32, height: u32, d3d_format: u32, blocks: &[u8]) -> Vec<u8> {
        let words = [handle, 0, width, height, d3d_format, blocks.len() as u32];
        let mut data: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        data.extend_from_slice(blocks);
        data
    }

    /// A renderer whose jobs start at the load (`MadeLevels::at_use` off): the tests of the jobs
    /// need no draws. The tests of the use rule turn it on.
    fn renderer() -> Renderer {
        let (mut renderer, _) = Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        renderer.made_levels.at_use = false;
        renderer
    }

    /// Runs frames of jobs until none waits; gives the GPU time of each frame in ms, with the
    /// blocks of the frame.
    fn run_all(renderer: &mut Renderer) -> Vec<(f64, u64)> {
        let mut frames = Vec::new();
        for _ in 0..1000 {
            let before = renderer.made_levels.counts.blocks;
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            renderer.run_made_levels(&mut encoder);
            let started = std::time::Instant::now();
            renderer.queue.submit([encoder.finish()]);
            let _ = renderer.device.poll(wgpu::PollType::wait_indefinitely());
            let blocks = renderer.made_levels.counts.blocks - before;
            if blocks == 0 {
                return frames;
            }
            frames.push((started.elapsed().as_secs_f64() * 1000.0, blocks));
        }
        panic!("the jobs do not end in 1000 frames");
    }

    /// The texels of each level of the texture of `handle`, as stored values 0..1 (red, green,
    /// blue, alpha), at the level's own size: the GPU's blocks read back and decoded on the CPU.
    /// Also the raw blocks of each level.
    fn levels_of(renderer: &Renderer, handle: u32, d3d_format: u32) -> Vec<(u32, u32, Vec<[f32; 4]>, Vec<u8>)> {
        let (texture, _) = renderer.texture_objects.get(&handle).expect("the texture");
        let block_bytes = if d3d_format == DXT1 { 8 } else { 16 };
        let mut levels = Vec::new();
        for level in 0..texture.mip_level_count() {
            let (width, height) = (
                made_levels::level_side(texture.width(), level),
                made_levels::level_side(texture.height(), level),
            );
            let (physical_width, physical_height) = (made_levels::physical(width), made_levels::physical(height));
            let row = physical_width / 4 * block_bytes;
            let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = renderer.device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("made levels test, a level"),
                size: u64::from(padded * physical_height / 4),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: physical_width,
                    height: physical_height,
                    depth_or_array_layers: 1,
                },
            );
            renderer.queue.submit([encoder.finish()]);
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, |result| result.expect("the read of a level"));
            let _ = renderer.device.poll(wgpu::PollType::wait_indefinitely());
            let blocks: Vec<u8> = {
                let mapped = buffer.slice(..).get_mapped_range().expect("the bytes of a level");
                mapped
                    .chunks(padded as usize)
                    .flat_map(|line| line[..row as usize].to_vec())
                    .collect()
            };
            let bgra = decode_dxt(d3d_format, physical_width as usize, physical_height as usize, &blocks);
            let mut texels = Vec::new();
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let p = &bgra[(y * physical_width as usize + x) * 4..][..4];
                    texels.push([p[2], p[1], p[0], p[3]].map(|v| f32::from(v) / 255.0));
                }
            }
            levels.push((width, height, texels, blocks));
        }
        levels
    }

    /// The next level by the filter of `role` on the CPU, with the shader's rule at the edge.
    fn shrink(role: Role, width: u32, height: u32, texels: &[[f32; 4]]) -> Vec<[f32; 4]> {
        let (next_width, next_height) = ((width >> 1).max(1), (height >> 1).max(1));
        let at = |x: u32, y: u32| texels[(y.min(height - 1) * width + x.min(width - 1)) as usize];
        let mut next = Vec::new();
        for y in 0..next_height {
            for x in 0..next_width {
                let (px, py) = (2 * x, 2 * y);
                next.push(made_levels::shrink_texel(
                    role,
                    [at(px, py), at(px + 1, py), at(px, py + 1), at(px + 1, py + 1)],
                ));
            }
        }
        next
    }

    /// Makes the levels of a checker texture and checks each level against the CPU filter of the
    /// level above as the GPU made it. Gives the GPU times of the frames.
    fn check_levels(d3d_format: u32, width: u32, height: u32, flags: u32, tolerance_alpha: f32) -> Vec<(f64, u64)> {
        let mut renderer = renderer();
        let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let blocks = checker(d3d_format, width, height);
        renderer.texture(&record(5, flags, width, height, d3d_format, &blocks));
        assert!(renderer.made_levels.waits(5), "no job for the texture");
        let frames = run_all(&mut renderer);
        assert!(!renderer.made_levels.waits(5));
        assert_eq!(renderer.made_levels.counts.done, 1);

        let role = Role::of_flags(flags);
        let levels = levels_of(&renderer, 5, d3d_format);
        assert_eq!(levels.len() as u32, made_levels::full_levels(width, height));
        // The null: level 0 reads back as the blocks that went up, so a lost read cannot pass.
        assert_eq!(levels[0].3, blocks, "level 0 does not read back as written");
        // The chain of the filter on the CPU from level 0, in floats as on the GPU: each level of
        // the GPU comes from the level above before its blocks.
        let (mut chain_width, mut chain_height, mut chain) = (width, height, levels[0].2.clone());
        for (level_width, level_height, made, raw) in &levels[1..] {
            let expected = shrink(role, chain_width, chain_height, &chain);
            (chain_width, chain_height) = (*level_width, *level_height);
            assert_eq!(expected.len(), made.len());
            for (index, (want, got)) in expected.iter().zip(made).enumerate() {
                let (x, y) = (index as u32 % level_width, index as u32 / level_width);
                for channel in 0..4 {
                    // A colour of 5 bits has steps of 8.2 of 255: half a step is the loss of the
                    // encoder; the CPU decoder (`decode_dxt`) rounds down, less than 1 more.
                    let tolerance = if channel == 3 { tolerance_alpha } else { 5.2 / 255.0 };
                    assert!(
                        (want[channel] - got[channel]).abs() <= tolerance,
                        "level {level_width} x {level_height}, texel ({x}, {y}), channel {channel}: {want:?} wanted, {got:?} made"
                    );
                }
            }
            if d3d_format == DXT1 {
                assert!(
                    !made_levels::has_cutout(raw),
                    "a transparent texel in level {level_width} x {level_height}"
                );
            }
            chain = expected;
        }
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        frames
    }

    fn print_times(name: &str, frames: &[(f64, u64)]) {
        let blocks: u64 = frames.iter().map(|f| f.1).sum();
        let ms: f64 = frames.iter().map(|f| f.0).sum();
        println!(
            "{name}: {} frames, {blocks} blocks, {ms:.3} ms of submit and wait (the first frame holds the upload of level 0): {frames:?}",
            frames.len()
        );
    }

    /// Test 2: a 1024 x 1024 DXT5 colour texture; prints the times of its frames for the budget.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_dxt5_colour_texture_of_1024() {
        let frames = check_levels(DXT5, 1024, 1024, 0, 1.0 / 255.0);
        // The charge: the encoder's blocks (W762 4.3). 21847 blocks of the levels; the tail (the
        // levels of 64 and less, 343 blocks of their own) is charged its 33 rows of blocks at the
        // 16 blocks of the BC3 region: 528.
        assert_eq!(frames.iter().map(|f| f.1).sum::<u64>(), 21847 - 343 + 528);
        print_times("1024 DXT5", &frames);
    }

    /// Test 2: a 2048 x 2048 DXT5 normal map, over more than one frame of the budget.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_dxt5_normal_map_of_2048() {
        let frames = check_levels(DXT5, 2048, 2048, made_levels::TEXTURE_NORMAL_MAP, 1.0 / 255.0);
        assert_eq!(frames.iter().map(|f| f.1).sum::<u64>(), 87383 - 343 + 528);
        assert!(
            frames.len() >= 2,
            "87383 blocks fit one frame of {}",
            made_levels::BLOCKS_PER_FRAME
        );
        print_times("2048 DXT5 normal map", &frames);
    }

    /// Test 2: a 512 x 512 DXT3 spec map; the alpha of 4 bits has steps of 17 of 255.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_dxt3_spec_map_of_512() {
        let frames = check_levels(DXT3, 512, 512, made_levels::TEXTURE_SPEC_MAP, 8.6 / 255.0);
        print_times("512 DXT3 spec map", &frames);
    }

    /// F2: a texture whose sides are not powers of 2: levels of 150, 75, 37 ... texels, written
    /// at whole blocks.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_dxt1_texture_of_300_by_200() {
        let frames = check_levels(DXT1, 300, 200, 0, 0.0);
        print_times("300 x 200 DXT1", &frames);
    }

    /// F3: a flat BC1 texture keeps its levels opaque (the fix pass), and the colour.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_flat_dxt1_texture_stays_opaque() {
        let mut renderer = renderer();
        let blocks: Vec<u8> = (0..64 * 64 / 16).flat_map(|_| flat_block(DXT1, FIRST)).collect();
        renderer.texture(&record(5, 0, 64, 64, DXT1, &blocks));
        run_all(&mut renderer);
        let levels = levels_of(&renderer, 5, DXT1);
        assert_eq!(levels.len(), 7);
        assert_eq!(levels[0].3, blocks, "level 0 does not read back as written");
        let first = levels[0].2[0];
        assert_eq!(first[3], 1.0);
        for (width, height, texels, raw) in &levels {
            assert!(!made_levels::has_cutout(raw), "level {width} x {height}");
            assert!(
                texels.iter().all(|t| *t == first),
                "level {width} x {height}: {:?}",
                texels[0]
            );
        }
    }

    /// F3: a DXT1 cut-out keeps its one level; the count says why.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_dxt1_cutout_keeps_one_level() {
        let mut renderer = renderer();
        let mut blocks = checker(DXT1, 16, 16);
        // The first block: three colours (the first not above the second) and index 3 at texel 0.
        blocks[..8].copy_from_slice(&[0x00, 0x10, 0x00, 0x20, 0x03, 0x00, 0x00, 0x00]);
        renderer.texture(&record(5, 0, 16, 16, DXT1, &blocks));
        assert!(!renderer.made_levels.waits(5));
        assert_eq!(renderer.made_levels.counts.skipped_cutout, 1);
        assert_eq!(renderer.texture_objects[&5].0.mip_level_count(), 1);
    }

    /// The census of the W762 measurement M3 (verdict 1028, N2): the one-level textures that are
    /// not dynamic, by larger side and kind, a decoded one too; the jobs that wait for a use, by
    /// larger side.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_the_census_counts_the_textures_by_size_and_kind() {
        let mut renderer = renderer();
        renderer.made_levels.at_use = true;
        let mut cutout = checker(DXT1, 16, 16);
        cutout[..8].copy_from_slice(&[0x00, 0x10, 0x00, 0x20, 0x03, 0x00, 0x00, 0x00]);
        renderer.texture(&record(1, 0, 16, 16, DXT1, &cutout));
        // 10 x 10: not a multiple of 4, so the CPU decodes it.
        renderer.texture(&record(2, 0, 10, 10, DXT1, &checker(DXT1, 12, 12)));
        renderer.texture(&record(3, 0, 64, 64, DXT5, &checker(DXT5, 64, 64)));
        renderer.texture(&record(4, 0, 128, 64, DXT3, &checker(DXT3, 128, 64)));
        renderer.texture(&record(5, made_levels::TEXTURE_DYNAMIC, 32, 32, DXT1, &checker(DXT1, 32, 32)));
        assert_eq!(renderer.counts.textures_decoded, 1);
        let census = renderer.made_levels.counts.census;
        assert_eq!(census, [[1, 0, 0, 1, 0], [0; 5], [0, 0, 1, 0, 0], [0, 1, 0, 0, 0]]);
        assert_eq!(
            renderer.made_levels.census_line(),
            "made mip levels by size: the one-level textures by their larger side: 16 or less: BC1 1, BC2 0, BC3 0, decoded 1, other 0; 32 or less: BC1 0, BC2 0, BC3 0, decoded 0, other 0; 64 or less: BC1 0, BC2 0, BC3 1, decoded 0, other 0; larger: BC1 0, BC2 1, BC3 0, decoded 0, other 0; the jobs that still wait for a use: 16 or less: 0, 32 or less: 0, 64 or less: 1, larger: 1"
        );
    }

    /// The pipelines of a live session come from a thread: a job waits for them, no frame makes
    /// them, and then the levels are made.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_job_waits_for_the_pipelines_of_the_thread() {
        let mut renderer = renderer();
        renderer.made_levels.start_pipelines(&renderer.device);
        renderer.texture(&record(5, 0, 64, 64, DXT5, &checker(DXT5, 64, 64)));
        let mut longest = std::time::Duration::ZERO;
        let mut waited = 0;
        for _ in 0..5000 {
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            let started = std::time::Instant::now();
            renderer.run_made_levels(&mut encoder);
            longest = longest.max(started.elapsed());
            renderer.queue.submit([encoder.finish()]);
            if !renderer.made_levels.waits(5) {
                break;
            }
            waited += 1;
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        println!("{waited} frames waited; the longest call took {longest:?}");
        assert!(
            waited > 0,
            "the first frame has the pipelines already: the test shows nothing"
        );
        assert_eq!(renderer.made_levels.counts.done, 1);
        let held = renderer.texture_objects[&5].0.clone();
        assert_eq!(held.mip_level_count(), 7);
    }

    /// Test 3: a write of level 0 starts the job again; a texture made again drops its job; the
    /// swap in a pinned slot is no handle that named two objects (no count, no log line); the
    /// texture made again keeps its new view.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_jobs_follow_the_texture_of_the_handle() {
        let mut renderer = renderer();
        let blocks = checker(DXT5, 64, 64);
        renderer.texture(&record(5, 0, 64, 64, DXT5, &blocks));
        assert_eq!(renderer.pin_texture(5), 1);
        renderer.texture_update(&update_record(5, 64, 64, DXT5, &blocks));
        assert!(renderer.made_levels.waits(5));
        assert_eq!(
            (renderer.made_levels.counts.queued, renderer.made_levels.counts.dropped),
            (2, 1)
        );
        run_all(&mut renderer);
        // Two swaps of the slot: to the level 0 view after the write, then to all levels.
        assert_eq!(renderer.made_levels.counts.swapped, 2);
        assert_eq!(renderer.counts.pinned_replaced, [0, 0]);
        let held = renderer.texture_objects[&5].0.clone();
        assert_eq!(renderer.pinned_textures[0].view.texture(), &held);

        // Made again under the same handle before its job ran: the old job goes, the new one
        // runs, and the view of the new texture is in the slot.
        renderer.texture(&record(5, 0, 64, 64, DXT5, &blocks));
        renderer.texture(&record(5, 0, 32, 32, DXT5, &checker(DXT5, 32, 32)));
        assert_eq!(renderer.made_levels.counts.dropped, 2);
        run_all(&mut renderer);
        let new = renderer.texture_objects[&5].0.clone();
        assert_eq!((new.width(), new.mip_level_count()), (32, 6));
        assert_eq!(renderer.pinned_textures[0].view.texture(), &new);
        assert_eq!(renderer.made_levels.counts.done, 2);
    }

    /// A replay makes all the queued levels in one frame (`MadeLevels::drain`, the W755 gate of
    /// 208ed37): four textures of 2048 x 2048, each with a level 1 of 65536 blocks, the whole
    /// budget of a frame. The null: with the live budget, one frame leaves jobs waiting.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_replay_makes_all_levels_in_one_frame() {
        let blocks = checker(DXT1, 2048, 2048);
        for drain in [false, true] {
            let mut renderer = renderer();
            renderer.made_levels.drain = drain;
            for handle in 1..=4 {
                renderer.texture(&record(handle, 0, 2048, 2048, DXT1, &blocks));
            }
            assert_eq!(renderer.made_levels.counts.queued, 4);
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            renderer.run_made_levels(&mut encoder);
            renderer.queue.submit([encoder.finish()]);
            let _ = renderer.device.poll(wgpu::PollType::wait_indefinitely());
            let waiting = (1..=4).filter(|&handle| renderer.made_levels.waits(handle)).count();
            let held = renderer.made_levels.held_bytes();
            let counts = &renderer.made_levels.counts;
            // The temporaries: the levels of the per-level path of 4 textures (levels 1 to 4) and
            // the atlas of the tail batch (W762), or level 1 of one texture.
            if drain {
                let per_level: u64 = (1..made_levels::tail_start(2048, 2048))
                    .map(|level| made_levels::temporary_bytes(2048, 2048, level, made_levels::Block::Bc1))
                    .sum();
                assert_eq!(per_level, 11_837_440);
                // All jobs are done, so only the atlas stays after the frame (verdict 1032, C2).
                assert!(held > 0, "the atlas of the tail batch stays until the next frame");
                assert_eq!((waiting, counts.done, counts.temporary_most), (0, 4, 4 * per_level + held));
                assert_eq!((counts.held_most, counts.held_last), (held, held));
            } else {
                // The job keeps its level 1 as the source of level 2: the Rgba16Float target of
                // 1024 x 1024.
                assert_eq!(
                    (waiting, counts.done, counts.temporary_most, counts.held_last),
                    (4, 0, 8_912_896, 1024 * 1024 * 8),
                    "the null: the budget of one frame"
                );
            }
            // A frame with an empty queue drops the atlas.
            if drain {
                let mut encoder = renderer.device.create_command_encoder(&Default::default());
                renderer.run_made_levels(&mut encoder);
                renderer.queue.submit([encoder.finish()]);
                assert_eq!(renderer.made_levels.held_bytes(), 0);
                assert_eq!(renderer.made_levels.counts.held_last, 0);
            }
        }
    }

    /// T6 (W770): with time stamps in an encoder, the reading of the first frame with work arrives
    /// within 4 frames, the fill then stops at a time, and the counts line says "time". The null:
    /// with the clock off (the tests' default), no reading arrives and the fill stops at the
    /// blocks, as the block budget did. 8 textures of 2048 x 2048: each level 1 has 65536 blocks.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_reading_arrives_and_the_fill_stops_at_a_time() {
        let blocks = checker(DXT1, 2048, 2048);
        for timed in [true, false] {
            let mut renderer = renderer();
            let needed = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
            assert!(
                renderer.device.features().contains(needed),
                "T6 needs time stamps in an encoder"
            );
            if timed {
                renderer.made_levels.time_the_work();
            }
            for handle in 1..=8 {
                renderer.texture(&record(handle, 0, 2048, 2048, DXT1, &blocks));
            }
            let mut first_reading = None;
            for frame in 1..=8 {
                renderer.counts.frames = frame;
                let mut encoder = renderer.device.create_command_encoder(&Default::default());
                renderer.run_made_levels(&mut encoder);
                renderer.queue.submit([encoder.finish()]);
                renderer.made_levels.after_submit();
                // The GPU ends the frame before the next: the map's callback runs in this wait.
                let _ = renderer.device.poll(wgpu::PollType::wait_indefinitely());
                if first_reading.is_none() && renderer.made_levels.counts.readings > 0 {
                    first_reading = Some(frame);
                }
            }
            let line = renderer.made_levels.report_line();
            let counts = &renderer.made_levels.counts;
            println!("timed {timed}: the first reading at frame {first_reading:?}; {line}");
            if timed {
                // The reading of frame 1 is taken at the start of frame 2.
                assert_eq!(first_reading, Some(2), "{line}");
                assert_eq!((counts.bad_readings, counts.delay_most), (0, 1), "{line}");
                assert!(counts.timed > 0, "frames that stopped at a time: {line}");
                assert!(counts.measured_most > 0.0, "{line}");
                assert!(line.contains("(time 0.50 ms)") && line.contains("the prices: "), "{line}");
            } else {
                assert_eq!((first_reading, counts.readings, counts.timed), (None, 0, 0), "{line}");
                assert!(line.contains("(blocks 65536 (a test))"), "{line}");
                assert!(counts.frame_most.units == 1 || counts.frame_most.charged <= made_levels::BLOCKS_PER_FRAME);
            }
        }
    }

    /// T6 (W770, addendum 2): each part's pair of time stamps gives its own reading. 16 textures
    /// of 256 x 256: the per-level path makes each level 1 (1024 blocks), and a batch the tails,
    /// in the first frame, so its reading has both parts. With the per-level path only (no
    /// batch), the frames give readings of the per-level part alone.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_each_part_gives_its_reading() {
        let blocks = checker(DXT1, 256, 256);
        for per_level_only in [false, true] {
            let mut renderer = renderer();
            renderer.made_levels.time_the_work();
            renderer.made_levels.per_level_only = per_level_only;
            for handle in 1..=16 {
                renderer.texture(&record(handle, 0, 256, 256, DXT1, &blocks));
            }
            for frame in 1..=6 {
                renderer.counts.frames = frame;
                let mut encoder = renderer.device.create_command_encoder(&Default::default());
                renderer.run_made_levels(&mut encoder);
                renderer.queue.submit([encoder.finish()]);
                renderer.made_levels.after_submit();
                let _ = renderer.device.poll(wgpu::PollType::wait_indefinitely());
            }
            let line = renderer.made_levels.report_line();
            let counts = &renderer.made_levels.counts;
            println!("per-level only {per_level_only}: {line}");
            assert_eq!(counts.bad_readings, 0, "{line}");
            assert!(counts.part_readings[0] > 0, "readings of the per-level part: {line}");
            if per_level_only {
                assert_eq!(counts.part_readings[1], 0, "no batch, no reading of it: {line}");
            } else {
                assert!(counts.part_readings[1] > 0, "readings of the batches: {line}");
                assert!(line.contains("ms a tail"), "the price of a tail: {line}");
            }
        }
    }

    /// DXT5 blocks of noise from a fixed generator, with only the end colours: each colour index
    /// is 0 or 1, and each alpha index is 0 (the first alpha). A decoder interpolates no texel,
    /// so its result has one right value ([`endpoint_texels`]). The two colours and the alpha of
    /// each block are noise, so the texels of a level differ.
    fn endpoint_noise(width: u32, height: u32, seed: u32) -> Vec<u8> {
        let mut state = seed;
        let mut byte = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        let mut blocks = Vec::new();
        for _ in 0..width / 4 * height / 4 {
            let (alpha_0, alpha_1) = (byte(), byte());
            blocks.extend([alpha_0, alpha_1, 0, 0, 0, 0, 0, 0]);
            blocks.extend([byte(), byte(), byte(), byte()]);
            blocks.extend([byte() & 0x55, byte() & 0x55, byte() & 0x55, byte() & 0x55]);
        }
        blocks
    }

    /// The texels of [`endpoint_noise`] blocks, red first. A decoder expands each channel of an
    /// end colour to 8 bits in one of two ways: by rounding (5 bits: c * 255 / 31, 6 bits:
    /// c * 255 / 63) or by bit replication (the high bits repeated in the low bits). The two
    /// differ by 1 for 14 values of the 96. `decode_dxt` does neither: it rounds down, and it
    /// truncates its interpolated colours.
    fn endpoint_texels(blocks: &[u8], width: u32, replication: bool) -> Vec<[u8; 4]> {
        let expand = |value: u16, bits: u32| {
            let (value, most) = (u32::from(value), (1u32 << bits) - 1);
            if replication {
                ((value << (8 - bits)) | (value >> (2 * bits - 8))) as u8
            } else {
                ((value * 255 * 2 + most) / (2 * most)) as u8
            }
        };
        let blocks_wide = (width / 4) as usize;
        let rows = blocks.len() / 16 / blocks_wide * 4;
        let mut texels = vec![[0u8; 4]; width as usize * rows];
        for (index, block) in blocks.chunks_exact(16).enumerate() {
            let (bx, by) = (index % blocks_wide, index / blocks_wide);
            let colours = [
                u16::from_le_bytes([block[8], block[9]]),
                u16::from_le_bytes([block[10], block[11]]),
            ];
            let indexes = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
            for texel in 0..16 {
                let colour = colours[(indexes >> (2 * texel) & 3) as usize];
                let rgb = [expand(colour >> 11, 5), expand(colour >> 5 & 63, 6), expand(colour & 31, 5)];
                let (x, y) = (bx * 4 + texel % 4, by * 4 + texel / 4);
                texels[y * width as usize + x] = [rgb[0], rgb[1], rgb[2], block[0]];
            }
        }
        texels
    }

    /// The texels of each level of the Rgba8 levels of `handle` (`Renderer::rgba8_levels`), as
    /// bytes (red, green, blue, alpha), with the size of the level.
    fn rgba8_levels_of(renderer: &Renderer, handle: u32) -> Vec<(u32, u32, Vec<[u8; 4]>)> {
        let texture = renderer.rgba8_levels.get(&handle).expect("the Rgba8 levels");
        assert_eq!(texture.format(), wgpu::TextureFormat::Rgba8Unorm);
        let mut levels = Vec::new();
        for level in 0..texture.mip_level_count() {
            let (width, height) = (
                made_levels::level_side(texture.width(), level),
                made_levels::level_side(texture.height(), level),
            );
            let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = renderer.device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("made levels test, an Rgba8 level"),
                size: u64::from(padded * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            renderer.queue.submit([encoder.finish()]);
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, |result| result.expect("the read of a level"));
            let _ = renderer.device.poll(wgpu::PollType::wait_indefinitely());
            let texels: Vec<[u8; 4]> = {
                let mapped = buffer.slice(..).get_mapped_range().expect("the bytes of a level");
                mapped
                    .chunks(padded as usize)
                    .flat_map(|line| line[..(width * 4) as usize].chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]))
                    .collect()
            };
            levels.push((width, height, texels));
        }
        levels
    }

    /// The largest difference, in steps of 255, of each level below 0 from the plain mean of
    /// the level above as the GPU made it.
    fn largest_step_from_the_mean(levels: &[(u32, u32, Vec<[f32; 4]>)]) -> f32 {
        let mut largest = 0.0f32;
        for pair in levels.windows(2) {
            let ((width, height, above), (_, _, made)) = (&pair[0], &pair[1]);
            let wanted = shrink(Role::Bump, *width, *height, above);
            assert_eq!(wanted.len(), made.len());
            for (want, got) in wanted.iter().zip(made) {
                for channel in 0..4 {
                    largest = largest.max((want[channel] - got[channel]).abs() * 255.0);
                }
            }
        }
        largest
    }

    fn as_stored(levels: Vec<(u32, u32, Vec<[u8; 4]>)>) -> Vec<(u32, u32, Vec<[f32; 4]>)> {
        levels
            .into_iter()
            .map(|(width, height, texels)| {
                let stored = texels.iter().map(|t| t.map(|v| f32::from(v) / 255.0)).collect();
                (width, height, stored)
            })
            .collect()
    }

    /// The largest difference, in steps of 255, of level 0 of the Rgba8 levels from the texels
    /// of the [`endpoint_noise`] blocks `blocks`: (by the nearer of the two expansions, by
    /// rounding, by bit replication).
    fn largest_step_from_the_blocks(level_0: &[[u8; 4]], width: u32, blocks: &[u8]) -> (u8, u8, u8) {
        let (rounded, replicated) = (endpoint_texels(blocks, width, false), endpoint_texels(blocks, width, true));
        assert_eq!(rounded.len(), level_0.len());
        let mut largest = (0, 0, 0);
        for ((got, a), b) in level_0.iter().zip(&rounded).zip(&replicated) {
            for c in 0..4 {
                let (by_a, by_b) = (got[c].abs_diff(a[c]), got[c].abs_diff(b[c]));
                largest = (largest.0.max(by_a.min(by_b)), largest.1.max(by_a), largest.2.max(by_b));
            }
        }
        largest
    }

    /// Verdict 1017, C: a DXT5 bump map gets `Rgba8Unorm` levels. Level 0 is the decode of its
    /// blocks; each level below is the plain mean of the level above, rounded to the byte. The
    /// texture of the handle keeps the game's blocks. The null: the same texels as a spec map (the
    /// same mean, in blocks) are far from the mean.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_dxt5_bump_map_gets_rgba8_levels() {
        let mut renderer = renderer();
        let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let blocks = endpoint_noise(64, 64, 3251);
        renderer.mark_bump(5);
        renderer.texture(&record(5, 0, 64, 64, DXT5, &blocks));
        assert!(renderer.made_levels.waits(5));
        let frames = run_all(&mut renderer);
        // The budget counts the blocks of each level, level 0 too: 256 + 64 + 16 + 4 + 1 + 1 + 1.
        assert_eq!(frames.iter().map(|f| f.1).sum::<u64>(), 343, "the blocks of levels 0 to 6");
        let counts = &renderer.made_levels.counts;
        assert_eq!(
            (counts.done, counts.rgba8, counts.remade_as_bump, counts.temporary_most),
            (1, 1, 0, 0)
        );

        let held = renderer.texture_objects[&5].0.clone();
        assert_eq!(held.format(), wgpu::TextureFormat::Bc3RgbaUnorm, "the game's blocks stay");
        let rgba8 = renderer.rgba8_levels[&5].clone();
        assert_eq!(renderer.textures[&5].texture(), &rgba8, "the handle shows the Rgba8 levels");
        // N1: the level count that a pass read at its build stays.
        assert_eq!(rgba8.mip_level_count(), held.mip_level_count());

        let levels = rgba8_levels_of(&renderer, 5);
        assert_eq!(levels.len(), 7);
        let from_blocks = largest_step_from_the_blocks(&levels[0].2, 64, &blocks);
        let from_mean = largest_step_from_the_mean(&as_stored(levels));
        println!("bump map: level 0 within {} of 255 of the decode of the end colours (by rounding {}, by bit replication {}); the levels within {from_mean:.3} of 255 of the plain mean", from_blocks.0, from_blocks.1, from_blocks.2);
        assert_eq!(from_blocks.0, 0, "level 0 is {from_blocks:?} of 255 from the decode");
        assert!(from_mean <= 0.5 + 1e-3, "a level is {from_mean} of 255 from the plain mean");

        // The null: blocks of made levels, with the same mean.
        let mut blocks_renderer = renderer_with_spec(&blocks);
        run_all(&mut blocks_renderer);
        let null = largest_step_from_the_mean(
            &levels_of(&blocks_renderer, 5, DXT5)
                .into_iter()
                .map(|(width, height, texels, _)| (width, height, texels))
                .collect::<Vec<_>>(),
        );
        println!("the null: the same texels in blocks are within {null:.1} of 255 of the plain mean");
        assert!(null > 8.0, "the null shows no loss of the blocks: {null}");

        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    /// The same 64 x 64 DXT5 texels as a spec map (made levels in blocks), under handle 5.
    fn renderer_with_spec(blocks: &[u8]) -> Renderer {
        let mut renderer = renderer();
        renderer.texture(&record(5, made_levels::TEXTURE_SPEC_MAP, 64, 64, DXT5, blocks));
        renderer
    }

    /// Verdict 1017, C and N1: a texture drawn as a colour first, with its levels made in blocks,
    /// then marked as a bump map, is made again as `Rgba8Unorm`. Its pinned slot (the array that
    /// the draws read) takes the view of the new levels, with the level count of its pass, and the
    /// swaps are no handle that named two objects. A write of level 0 makes them again.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_late_bump_mark_makes_the_levels_again() {
        let mut renderer = renderer();
        let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let blocks = endpoint_noise(64, 64, 7);
        renderer.texture(&record(5, 0, 64, 64, DXT5, &blocks));
        assert_eq!(renderer.pin_texture(5), 1);
        run_all(&mut renderer);
        let held = renderer.texture_objects[&5].0.clone();
        assert_eq!(renderer.pinned_textures[0].view.texture(), &held, "the levels in blocks");

        renderer.mark_bump(5);
        renderer.mark_bump(5);
        assert_eq!(renderer.made_levels.counts.remade_as_bump, 1, "one remake for two marks");
        assert!(renderer.made_levels.waits(5));
        assert_eq!(
            renderer.pinned_textures[0].view.texture(),
            &held,
            "level 0 until the new levels"
        );
        run_all(&mut renderer);
        let rgba8 = renderer.rgba8_levels[&5].clone();
        assert_eq!(
            renderer.pinned_textures[0].view.texture(),
            &rgba8,
            "the draws read the new levels"
        );
        assert_eq!(renderer.textures[&5].texture(), &rgba8);
        assert_eq!(rgba8.mip_level_count(), held.mip_level_count());
        let levels = rgba8_levels_of(&renderer, 5);
        assert!(largest_step_from_the_blocks(&levels[0].2, 64, &blocks).0 == 0);
        assert!(largest_step_from_the_mean(&as_stored(levels)) <= 0.5 + 1e-3);

        // A write of level 0: the view goes back to level 0 of the blocks, and new Rgba8 levels
        // come from the new blocks.
        let written = endpoint_noise(64, 64, 8);
        renderer.texture_update(&update_record(5, 64, 64, DXT5, &written));
        assert!(renderer.made_levels.waits(5));
        assert_eq!(renderer.pinned_textures[0].view.texture(), &held);
        assert!(!renderer.rgba8_levels.contains_key(&5));
        run_all(&mut renderer);
        let again = renderer.rgba8_levels[&5].clone();
        assert_eq!(renderer.pinned_textures[0].view.texture(), &again);
        let levels = rgba8_levels_of(&renderer, 5);
        assert!(largest_step_from_the_blocks(&levels[0].2, 64, &written).0 == 0);
        assert!(largest_step_from_the_mean(&as_stored(levels)) <= 0.5 + 1e-3);

        // Each swap of the slot was one of made levels: blocks, level 0, Rgba8, level 0, Rgba8.
        assert_eq!(renderer.counts.pinned_replaced, [0, 0]);
        assert_eq!(renderer.made_levels.counts.swapped, 5);
        assert_eq!(renderer.made_levels.counts.rgba8, 2);
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    /// Words as the bytes of a record.
    fn bytes_of_words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    /// Verdict 1019, C2: the material and the instance come before the texture. The table's slot
    /// pins its sampler at the insert, when the texture is not known: the material's filter 3, a
    /// point mip. The texture's record then gets made levels, and the instance goes into the
    /// table again (`Player::texture_made_late`): its slot pins the sampler with no mip filter,
    /// level 0 only. The null: a texture without made levels (one the game writes again) puts no
    /// instance into the table again.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_table_slot_made_before_its_texture_reads_level_0() {
        use crate::material::{BASE, WORDS};
        let point_mip = [1, 1, 1, 1, 1];
        let level_0 = [1, 1, 1, 1, 0];
        for made in [true, false] {
            let mut player = crate::Player::new(renderer());
            // Three vertices of a position and one set of coordinates (D3DFVF_XYZ | D3DFVF_TEX1),
            // a list of one triangle.
            let mut geometry = bytes_of_words(&[0x70, 1, 0, 0x102, 20, 3, 3, 0]);
            geometry.extend(std::iter::repeat_n(0u8, 3 * 20));
            geometry.extend([0u8, 0, 1, 0, 2, 0]);
            player.feed(crate::tag::GEOMETRY, &geometry);
            assert!(player.renderer.geometries.contains_key(&0x70), "the geometry");
            // A material with texture 5 in the base map: wrap (clamp 3), filter 3.
            let mut material = [0u32; 1 + WORDS];
            material[0] = 0x60;
            material[1 + 8 + BASE * 5..][..5].copy_from_slice(&[5, 3, 3, 0, 1]);
            player.feed(crate::tag::MATERIAL, &bytes_of_words(&material));
            // An instance in the table: identity rotation, a bound of radius 1.
            let mut instance = [0u32; 44];
            instance[..5].copy_from_slice(&[1, 0, crate::retained::INSTANCE_BLOCK, 0x70, 0x60]);
            for row in 0..3 {
                instance[5 + row * 5] = 1.0f32.to_bits();
            }
            instance[43] = 1.0f32.to_bits();
            player.feed(crate::tag::INSTANCE, &bytes_of_words(&instance));
            let pinned = |player: &crate::Player, values| player.renderer.pinned_samplers.iter().any(|(v, _)| *v == values);
            assert!(player.renderer.is_pinned(5), "the slot pins the texture before its record");
            assert!(pinned(&player, point_mip) && !pinned(&player, level_0), "made {made}");

            let flags = if made { 0 } else { made_levels::TEXTURE_DYNAMIC };
            player.feed(crate::tag::TEXTURE, &record(5, flags, 64, 64, DXT5, &checker(DXT5, 64, 64)));
            assert_eq!(player.renderer.made_level_kinds.contains_key(&5), made);
            assert_eq!(player.retained.counts.refreshed_for_texture, made as u64, "made {made}");
            assert_eq!(pinned(&player, level_0), made, "made {made}");
        }
    }

    /// W720: an instance whose material names another texture at each step, as a flipbook does.
    /// The first turn puts each picture into the arrays; the turns after it change no array, so
    /// no group of them is made again. A picture that the game lets go leaves its slot.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_flipbook_changes_no_array_after_its_first_turn() {
        use crate::material::{BASE, WORDS};
        const PICTURES: std::ops::Range<u32> = 5..15;
        let mut player = crate::Player::new(renderer());
        let mut geometry = bytes_of_words(&[0x70, 1, 0, 0x102, 20, 3, 3, 0]);
        geometry.extend(std::iter::repeat_n(0u8, 3 * 20));
        geometry.extend([0u8, 0, 1, 0, 2, 0]);
        player.feed(crate::tag::GEOMETRY, &geometry);
        for picture in PICTURES {
            let texture = record(picture, made_levels::TEXTURE_DYNAMIC, 64, 64, DXT5, &checker(DXT5, 64, 64));
            player.feed(crate::tag::TEXTURE, &texture);
            let mut material = [0u32; 1 + WORDS];
            material[0] = 0x60 + picture;
            material[1 + 8 + BASE * 5..][..5].copy_from_slice(&[picture, 3, 3, 0, 1]);
            player.feed(crate::tag::MATERIAL, &bytes_of_words(&material));
        }
        let turn = |player: &mut crate::Player| {
            player.renderer.array_groups_dropped = false;
            for picture in PICTURES {
                let mut instance = [0u32; 44];
                instance[..5].copy_from_slice(&[1, 0, crate::retained::INSTANCE_BLOCK, 0x70, 0x60 + picture]);
                for row in 0..3 {
                    instance[5 + row * 5] = 1.0f32.to_bits();
                }
                instance[43] = 1.0f32.to_bits();
                player.feed(crate::tag::INSTANCE, &bytes_of_words(&instance));
            }
            player.renderer.array_groups_dropped
        };
        assert!(turn(&mut player), "the first turn fills the arrays");
        // The arrays of the next frame hold the new slots.
        if player.renderer.begin_frame_arrays() {
            player.renderer.pin_into_frame();
        }
        assert!(!turn(&mut player), "the second turn");
        assert!(!turn(&mut player), "the third turn");
        assert_eq!(player.renderer.counts.textures_unpinned, 0);

        // The game lets a picture go that nothing uses now, then the picture in use.
        let last = PICTURES.end - 1;
        for (picture, kept) in [(PICTURES.start, false), (last, true)] {
            let view = player.renderer.textures[&picture].clone();
            player.renderer.gone_textures.push((picture, view));
            player.renderer.drop_gone_textures();
            assert_eq!(player.renderer.is_pinned(picture), kept, "picture {picture}");
        }
    }

    /// The slots kept with no use have a bound, and the oldest goes first.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_slots_kept_with_no_use_have_a_bound() {
        let mut renderer = renderer();
        let bound = crate::retained::IDLE_SLOTS as u32;
        for handle in 1..=bound + 2 {
            renderer.texture(&record(
                handle,
                made_levels::TEXTURE_DYNAMIC,
                4,
                4,
                DXT1,
                &checker(DXT1, 4, 4),
            ));
            assert_ne!(renderer.pin_texture(handle), 0);
        }
        for handle in 1..=bound + 2 {
            renderer.unpin_texture(handle);
        }
        assert_eq!(renderer.pinned_idle.len() as u32, bound);
        assert!(!renderer.is_pinned(1) && !renderer.is_pinned(2) && renderer.is_pinned(3));
        // A slot taken again is not among them.
        renderer.pin_texture(3);
        assert_eq!(renderer.pinned_idle.len() as u32, bound - 1);
    }

    /// The cast of an instance that is off stays off when its slots are made again: the plugin
    /// sends a change only. Here a geometry sent again and a texture that comes late, each of which
    /// put a caster that the engine does not draw back into the shadow map. A record of the instance
    /// sets the cast on, and an id that is deleted leaves no state for the next instance of it.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_cast_that_is_off_stays_off_when_the_slots_are_made_again() {
        use crate::material::{BASE, WORDS};
        let mut player = crate::Player::new(renderer());
        let geometry = |revision: u32| {
            let mut data = bytes_of_words(&[0x70, revision, 0, 0x102, 20, 3, 3, 0]);
            data.extend(std::iter::repeat_n(0u8, 3 * 20));
            data.extend([0u8, 0, 1, 0, 2, 0]);
            data
        };
        player.feed(crate::tag::GEOMETRY, &geometry(1));
        let mut material = [0u32; 1 + WORDS];
        material[0] = 0x60;
        material[1 + 8 + BASE * 5..][..5].copy_from_slice(&[5, 3, 3, 0, 1]);
        player.feed(crate::tag::MATERIAL, &bytes_of_words(&material));
        let mut instance = [0u32; 44];
        instance[..5].copy_from_slice(&[1, 0, crate::retained::INSTANCE_BLOCK, 0x70, 0x60]);
        for row in 0..3 {
            instance[5 + row * 5] = 1.0f32.to_bits();
        }
        instance[43] = 1.0f32.to_bits();
        let instance = bytes_of_words(&instance);
        let off = bytes_of_words(&[1, 1]);

        player.feed(crate::tag::INSTANCE, &instance);
        assert_eq!(player.retained.cast_off_count(), 0);
        player.feed(crate::tag::INSTANCE_CAST, &off);
        assert_eq!(player.retained.cast_off_count(), 1);

        player.feed(crate::tag::GEOMETRY, &geometry(2));
        assert_eq!(player.retained.counts.refreshed, 1, "the geometry makes the slots again");
        assert_eq!(player.retained.cast_off_count(), 1, "after a geometry sent again");
        player.feed(crate::tag::TEXTURE, &record(5, 0, 64, 64, DXT5, &checker(DXT5, 64, 64)));
        assert_eq!(
            player.retained.counts.refreshed_for_texture, 1,
            "the texture makes them again"
        );
        assert_eq!(player.retained.cast_off_count(), 1, "after a late texture");

        player.feed(crate::tag::INSTANCE, &instance);
        assert_eq!(player.retained.cast_off_count(), 0, "its record sets the cast on");
        player.feed(crate::tag::INSTANCE_CAST, &off);
        player.feed(crate::tag::INSTANCE_DELETE, &bytes_of_words(&[1]));
        player.feed(crate::tag::INSTANCE, &instance);
        assert_eq!(player.retained.cast_off_count(), 0, "a deleted id leaves nothing");
    }

    /// A texture that the game writes again gets no job.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_dynamic_texture_gets_no_job() {
        let mut renderer = renderer();
        renderer.texture(&record(5, made_levels::TEXTURE_DYNAMIC, 64, 64, DXT5, &checker(DXT5, 64, 64)));
        assert!(!renderer.made_levels.waits(5));
        assert_eq!(renderer.texture_objects[&5].0.mip_level_count(), 1);
    }

    /// Starts a frame of the player on a 64 x 64 back buffer: the make point of the levels.
    fn start_frame(player: &mut crate::Player) {
        let device = player.renderer.device.clone();
        let target = |format| {
            device.counted_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 64,
                    height: 64,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let color = target(wgpu::TextureFormat::Rgba8Unorm);
        let depth = target(player.renderer.depth_format);
        player.begin_frame(&color, Rc::new(depth.counted_view(&Default::default())), false);
    }

    /// A scene of `kind` into the back buffer, with the world camera for a scene that is not UI.
    fn begin_scene(player: &mut crate::Player, kind: u32) {
        let mut data = vec![0u8; 512];
        data[4..8].copy_from_slice(&kind.to_le_bytes());
        let camera = if kind == crate::scene::SCENE_UI {
            0
        } else {
            crate::SCENE_WORLD_CAMERA
        };
        data[20..24].copy_from_slice(&(crate::SCENE_BACK_BUFFER | camera).to_le_bytes());
        player.feed(crate::tag::SCENE_BEGIN, &data);
    }

    /// A shape record of geometry 0x70 with `material`: no lights, no bones, the identity world.
    fn shape_record(material: u32) -> Vec<u8> {
        let mut words = [0u32; 36];
        words[..2].copy_from_slice(&[0x70, material]);
        for row in 0..4 {
            words[5 + row * 5] = 1.0f32.to_bits();
        }
        // The alpha of the material, the last of its colours.
        words[21 + 13] = 1.0f32.to_bits();
        bytes_of_words(&words)
    }

    /// The W762 design 4.8 (verdict 1016 C2, verdict 1021 C1): a texture's job waits for its first
    /// use in a draw that reads its levels. Texture 5 loads at frame N and a world draw first
    /// reads it at N + 2: its job starts at N + 2 and its levels swap in at the next make point.
    /// Texture 6, drawn only in the UI scene, and texture 7, drawn only by a point stage (filter
    /// 3: level 0 only, `sky_read::level_filter`), never start a job. The null: with the rule off
    /// (`MadeLevels::at_use` false) all three start at the load.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_job_waits_for_the_first_use_of_its_texture() {
        use crate::material::{BASE, WORDS};
        for at_use in [true, false] {
            let mut player = crate::Player::new(renderer());
            player.renderer.made_levels.at_use = at_use;
            start_frame(&mut player);
            let mut geometry = bytes_of_words(&[0x70, 1, 0, 0x102, 20, 3, 3, 0]);
            geometry.extend(std::iter::repeat_n(0u8, 3 * 20));
            geometry.extend([0u8, 0, 1, 0, 2, 0]);
            player.feed(crate::tag::GEOMETRY, &geometry);
            // Materials 0x61, 0x62, 0x63 with textures 5, 6, 7 in the base map: wrap, and the
            // filters 2 (a linear filter between levels), 2 and 3 (point).
            for (material, texture, filter) in [(0x61, 5, 2), (0x62, 6, 2), (0x63, 7, 3)] {
                let mut words = [0u32; 1 + WORDS];
                words[0] = material;
                words[1 + 8 + BASE * 5..][..5].copy_from_slice(&[texture, 3, filter, 0, 1]);
                player.feed(crate::tag::MATERIAL, &bytes_of_words(&words));
            }
            let loaded_at = player.renderer.counts.frames;
            for handle in [5, 6, 7] {
                player.feed(crate::tag::TEXTURE, &record(handle, 0, 64, 64, DXT5, &checker(DXT5, 64, 64)));
            }
            let started = |player: &crate::Player| [5, 6, 7].map(|handle| player.renderer.made_levels.waits(handle));
            assert_eq!(started(&player), [!at_use; 3], "at the load, at_use {at_use}");
            if !at_use {
                continue;
            }
            assert!([5, 6, 7]
                .iter()
                .all(|&handle| player.renderer.made_levels.waits_for_use(handle)));

            // Frame N + 1: texture 6 in the UI scene.
            player.feed(crate::tag::FRAME_END, &[]);
            start_frame(&mut player);
            begin_scene(&mut player, crate::scene::SCENE_UI);
            player.feed(crate::tag::SHAPE, &shape_record(0x62));
            assert_eq!(player.renderer.counts.shape_draws, 1, "the UI draw");
            assert_eq!(started(&player), [false; 3], "a draw of the UI is no use");

            // Frame N + 2: textures 5 and 7 in the world scene.
            player.feed(crate::tag::FRAME_END, &[]);
            start_frame(&mut player);
            begin_scene(&mut player, crate::scene::SCENE_WORLD);
            player.feed(crate::tag::SHAPE, &shape_record(0x61));
            player.feed(crate::tag::SHAPE, &shape_record(0x63));
            assert_eq!(player.renderer.counts.shape_draws, 3, "the world draws");
            assert_eq!(player.renderer.counts.frames, loaded_at + 2);
            assert_eq!(started(&player), [true, false, false], "the first use of texture 5");
            assert!(player.renderer.made_levels.waits_for_use(6) && player.renderer.made_levels.waits_for_use(7));

            // The next make point makes the levels of texture 5 and swaps its view.
            player.feed(crate::tag::FRAME_END, &[]);
            start_frame(&mut player);
            let counts = &player.renderer.made_levels.counts;
            assert_eq!((counts.done, counts.first_uses, counts.unused), (1, 1, 3));
            assert_eq!(counts.last_done, loaded_at + 3);
            assert!(player
                .renderer
                .made_levels
                .report_line()
                .contains("(1 started by a use, 2 still wait)"));
        }
    }

    /// The use rule of W762 4.8 and the PBR maps of W755: a use of stage 0's texture is a use of
    /// its normal and spec maps, which the PBR shader reads with stage 0's sampler. Texture 5 (a
    /// linear filter between levels) has the maps 8 and 9; texture 7 (a point stage) has the maps
    /// 10 and 11. A world draw of each starts 5, 8 and 9; 7, 10 and 11 wait. The null: without the
    /// table of the maps, 8 and 9 wait (the fault of the M1 replays of 2026-12-10: with
    /// `MGE_XE_PBR`, 198 of 248 textures of balmora-day-h2 never started).
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_use_of_a_texture_is_a_use_of_its_pbr_maps() {
        use crate::material::{BASE, WORDS};
        for with_maps in [true, false] {
            let mut player = crate::Player::new(renderer());
            player.renderer.made_levels.at_use = true;
            start_frame(&mut player);
            let mut geometry = bytes_of_words(&[0x70, 1, 0, 0x102, 20, 3, 3, 0]);
            geometry.extend(std::iter::repeat_n(0u8, 3 * 20));
            geometry.extend([0u8, 0, 1, 0, 2, 0]);
            player.feed(crate::tag::GEOMETRY, &geometry);
            for (material, texture, filter) in [(0x61, 5, 2), (0x63, 7, 3)] {
                let mut words = [0u32; 1 + WORDS];
                words[0] = material;
                words[1 + 8 + BASE * 5..][..5].copy_from_slice(&[texture, 3, filter, 0, 1]);
                player.feed(crate::tag::MATERIAL, &bytes_of_words(&words));
            }
            if with_maps {
                player.renderer.companions.insert(5, [8, 9, 0]);
                player.renderer.companions.insert(7, [10, 11, 0]);
            }
            let handles = [5, 7, 8, 9, 10, 11];
            for handle in handles {
                player.feed(crate::tag::TEXTURE, &record(handle, 0, 64, 64, DXT5, &checker(DXT5, 64, 64)));
            }
            player.feed(crate::tag::FRAME_END, &[]);
            start_frame(&mut player);
            begin_scene(&mut player, crate::scene::SCENE_WORLD);
            player.feed(crate::tag::SHAPE, &shape_record(0x61));
            player.feed(crate::tag::SHAPE, &shape_record(0x63));
            assert_eq!(player.renderer.counts.shape_draws, 2, "the world draws");
            let started = handles.map(|handle| player.renderer.made_levels.waits(handle));
            assert_eq!(
                started,
                [true, false, with_maps, with_maps, false, false],
                "with the maps {with_maps}"
            );
        }
    }

    /// The blocks of level 0: each block with its own two colours and indexes from a hash of its
    /// place, so that the levels hold many values. A DXT1 block has four colours (the first above
    /// the second): no cut-out.
    fn noise(d3d_format: u32, width: u32, height: u32) -> Vec<u8> {
        let hash = |x: u32, y: u32, salt: u32| {
            let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ salt.wrapping_mul(0xC2B2_AE3D);
            h ^= h >> 15;
            h = h.wrapping_mul(0x2C1B_3C6D);
            h ^ (h >> 12)
        };
        let mut blocks = Vec::new();
        for y in 0..height / 4 {
            for x in 0..width / 4 {
                match d3d_format {
                    DXT3 => blocks.extend(hash(x, y, 1).to_le_bytes().into_iter().chain(hash(x, y, 2).to_le_bytes())),
                    DXT5 => {
                        let alpha = hash(x, y, 3).to_le_bytes();
                        blocks.extend([alpha[0] | 0x80, alpha[1] & 0x7F]);
                        blocks.extend(&hash(x, y, 4).to_le_bytes()[..3]);
                        blocks.extend(&hash(x, y, 5).to_le_bytes()[..3]);
                    }
                    _ => {}
                }
                let colours = hash(x, y, 6);
                let (a, b) = ((colours & 0xFFFF) as u16, (colours >> 16) as u16);
                let (first, second) = (a.max(b) | 1, a.min(b) & !1);
                blocks.extend(first.to_le_bytes());
                blocks.extend(second.to_le_bytes());
                blocks.extend(hash(x, y, 7).to_le_bytes());
            }
        }
        blocks
    }

    /// The ways to make the levels in the test of the two paths.
    #[derive(Clone, Copy, PartialEq)]
    enum Path {
        PerLevel,
        /// The per-level path as before W762: no rounding in the shader, the store rounds.
        PerLevelStoreRounds,
        Tails,
        /// The null of the rounding: the tail batch with no rounding between its levels.
        TailsUnrounded,
    }

    /// The raw blocks of each level of a texture made from `blocks` on the path `path`.
    fn levels_by_path(d3d_format: u32, width: u32, height: u32, flags: u32, blocks: &[u8], path: Path) -> Vec<Vec<u8>> {
        let mut renderer = renderer();
        let tails = matches!(path, Path::Tails | Path::TailsUnrounded);
        renderer.made_levels.per_level_only = !tails;
        renderer.made_levels.level_without_rounding = path == Path::PerLevelStoreRounds;
        renderer.made_levels.tail_without_rounding = path == Path::TailsUnrounded;
        let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
        renderer.texture(&record(5, flags, width, height, d3d_format, blocks));
        run_all(&mut renderer);
        assert!(!renderer.made_levels.waits(5));
        assert_eq!(renderer.made_levels.counts.frame_most.batches, u32::from(tails));
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        levels_of(&renderer, 5, d3d_format).into_iter().map(|level| level.3).collect()
    }

    /// T2 of the W762 design: the tail batch makes the same bytes in each level as the per-level
    /// path, for each block format, role and the sizes of T1. The null: with no rounding to
    /// `Rgba16Float` between the levels of a tail, some level differs. Also printed, not asserted
    /// (it depends on the GPU): the textures whose levels differ from the per-level path as before
    /// W762, where the store rounded.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_the_tail_batch_makes_the_bytes_of_the_per_level_path() {
        let roles = [0, made_levels::TEXTURE_NORMAL_MAP, made_levels::TEXTURE_SPEC_MAP];
        let (mut differs_without_rounding, mut differs_from_before, mut cases) = (0, 0, 0);
        for d3d_format in [DXT1, DXT3, DXT5] {
            for (width, height) in [(8, 8), (8, 512), (256, 64), (4096, 4096)] {
                let blocks = noise(d3d_format, width, height);
                for flags in roles {
                    let case = format!("format {d3d_format:#x}, {width} x {height}, flags {flags}");
                    let made = |path| levels_by_path(d3d_format, width, height, flags, &blocks, path);
                    let per_level = made(Path::PerLevel);
                    let batched = made(Path::Tails);
                    assert_eq!(per_level.len(), batched.len(), "{case}");
                    for (level, (want, got)) in per_level.iter().zip(&batched).enumerate() {
                        assert!(want == got, "{case}: level {level} differs");
                    }
                    cases += 1;
                    differs_from_before += usize::from(made(Path::PerLevelStoreRounds) != per_level);
                    if width == 4096 {
                        differs_without_rounding += usize::from(made(Path::TailsUnrounded) != per_level);
                    }
                }
            }
        }
        println!("without the rounding: {differs_without_rounding} of 9 textures of 4096 differ");
        println!("against the per-level path before W762: {differs_from_before} of {cases} textures differ");
        assert!(differs_without_rounding > 0, "the null: the rounding changes no byte");
    }

    /// T3 of the W762 design: one frame with textures at their tails makes them in one compute
    /// pass, with at most 3 encoder dispatches, and copies each source and each level.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_one_batch_makes_the_tails_of_a_frame() {
        let mut renderer = renderer();
        renderer.made_levels.drain = true;
        // 64 x 64 textures: level 1 on the per-level path, levels 2 to 6 in the tail.
        let formats = [DXT1, DXT3, DXT5, DXT1, DXT5];
        for (handle, d3d_format) in (1..).zip(formats) {
            renderer.texture(&record(handle, 0, 64, 64, d3d_format, &noise(d3d_format, 64, 64)));
        }
        let frames = run_all(&mut renderer);
        assert_eq!(frames.len(), 1);
        let n = formats.len() as u32;
        let work = renderer.made_levels.counts.frame_most;
        assert_eq!((work.batches, work.tail_textures), (1, n));
        assert_eq!(work.levels, n * 6);
        // n passes of level 1, one of the batch.
        assert_eq!(work.passes, n + 1);
        // Level 1: the filter, the encoder, and the opaque pass for the 2 DXT1 textures; the
        // batch: the kernel, 3 regions, the opaque pass.
        assert_eq!(work.dispatches, 2 * n + 2 + 1 + 3 + 1);
        // Level 1: one copy each; the batch: one source and 5 levels each.
        assert_eq!(work.copies, n + n * (1 + 5));
    }

    /// C1 of verdict 1014: with the drain, tails that pass the height of the atlas are made in one
    /// frame, in more than one batch.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_drained_frame_makes_tails_past_the_atlas_height() {
        let mut drained = renderer();
        drained.made_levels.drain = true;
        // A 64 x 64 BC1 tail has 36 rows.
        let rows = drained.device.limits().max_texture_dimension_2d;
        let count = rows / 36 + 3;
        let blocks = checker(DXT1, 64, 64);
        for handle in 1..=count {
            drained.texture(&record(handle, 0, 64, 64, DXT1, &blocks));
        }
        let scope = drained.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let frames = run_all(&mut drained);
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        assert_eq!(frames.len(), 1);
        assert!((1..=count).all(|handle| !drained.made_levels.waits(handle)));
        let work = drained.made_levels.counts.frame_most;
        assert_eq!(
            (work.batches, work.tail_textures, drained.made_levels.counts.done),
            (2, count, count)
        );
        // The null: with the budget, the first frame leaves tails waiting.
        let mut budget = renderer();
        for handle in 1..=count {
            budget.texture(&record(handle, 0, 64, 64, DXT1, &blocks));
        }
        let frames = run_all(&mut budget);
        assert!(frames.len() > 1);
    }

    /// A2 of the W762 design (verdict 1032, addendum 2): with a cap of 16 MB of temporaries, the
    /// drain makes the levels over more than one frame, and each level has the bytes of the
    /// drain in one frame (the replay's cap of 1 GB). The levels of one 2048 x 2048 texture take
    /// about 12 MB, so the second one passes the cap. The null: with 1 GB, one frame.
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_capped_drain_makes_the_bytes_of_one_frame() {
        let textures = [(DXT1, 2048, 2048), (DXT5, 2048, 2048), (DXT1, 1024, 1024), (DXT3, 64, 64)];
        let made = |cap: u64| {
            let mut renderer = renderer();
            renderer.made_levels.drain = true;
            renderer.made_levels.fixed_cap = Some(cap);
            let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
            for (handle, (d3d_format, width, height)) in (1..).zip(textures) {
                renderer.texture(&record(
                    handle,
                    0,
                    width,
                    height,
                    d3d_format,
                    &noise(d3d_format, width, height),
                ));
            }
            let frames = run_all(&mut renderer).len();
            let error = pollster::block_on(scope.pop());
            assert!(error.is_none(), "{error:?}");
            let counts = &renderer.made_levels.counts;
            let facts = (frames, counts.capped_frames, counts.temporary_most, counts.cap_source);
            let levels: Vec<Vec<Vec<u8>>> = (1..)
                .zip(textures)
                .map(|(handle, (d3d_format, ..))| {
                    levels_of(&renderer, handle, d3d_format)
                        .into_iter()
                        .map(|level| level.3)
                        .collect()
                })
                .collect();
            (facts, levels)
        };
        // The live rule (no fixed cap): the lower of 1 GB and the memory budget less its use.
        let mut live = renderer();
        live.texture(&record(1, 0, 64, 64, DXT1, &noise(DXT1, 64, 64)));
        run_all(&mut live);
        let budget = crate::gpu::memory_budget(&live.device);
        let counts = &live.made_levels.counts;
        println!(
            "the live cap: {} bytes, {:?}; the memory budget and use {budget:?}",
            counts.cap, counts.cap_source
        );
        let want_live = match budget {
            Some((budget, used)) if budget - used < made_levels::TEMPORARY_CAP => {
                (budget - used, made_levels::CapSource::Budget)
            }
            _ => (made_levels::TEMPORARY_CAP, made_levels::CapSource::Fallback),
        };
        // The use moves between the two reads, so only the source and the 1 GB case are exact.
        assert_eq!(counts.cap_source, want_live.1);
        assert!(counts.cap <= made_levels::TEMPORARY_CAP);
        let (one, want) = made(made_levels::TEMPORARY_CAP);
        let (split, got) = made(16 << 20);
        println!("1 GB: frames, capped frames, most temporaries, source {one:?}; 16 MB: {split:?}");
        assert_eq!(
            (one.0, one.1, one.3),
            (1, 0, made_levels::CapSource::Fixed),
            "the null: one frame"
        );
        assert!(split.0 > 1 && split.1 > 0, "the cap splits the drain: {split:?}");
        assert!(split.2 < one.2, "the cap lowers the most temporaries of a frame");
        for (index, (want, got)) in want.iter().zip(&got).enumerate() {
            for (level, (want, got)) in want.iter().zip(got).enumerate() {
                assert!(want == got, "texture {index} ({:?}): level {level} differs", textures[index]);
            }
        }
    }

    /// A batch of all three block formats: its BC2 and BC3 regions start below row 0 of the atlas,
    /// and their tails get the bytes of the per-level path in each level (T2 has one texture in a
    /// batch, so each region starts at row 0). The null: the encoder as the submodule has it,
    /// with no row offset in its reads of the colour, makes other bytes (the fault found in the
    /// replays of W762 M1, 2026-12-10).
    #[test]
    #[ignore = "needs a GPU"]
    fn made_levels_gpu_a_batch_of_all_block_formats_makes_the_bytes_of_the_per_level_path() {
        let textures = [
            (DXT1, 64, 64, 0),
            (DXT5, 64, 64, 0),
            (DXT3, 128, 64, made_levels::TEXTURE_SPEC_MAP),
            (DXT5, 256, 256, made_levels::TEXTURE_NORMAL_MAP),
            (DXT1, 8, 512, 0),
        ];
        let made = |per_level_only: bool, encoder_without_offset: bool| -> Vec<Vec<Vec<u8>>> {
            let mut renderer = renderer();
            renderer.made_levels.drain = true;
            renderer.made_levels.per_level_only = per_level_only;
            renderer.made_levels.encoder_without_offset = encoder_without_offset;
            let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
            for (handle, (d3d_format, width, height, flags)) in (1..).zip(textures) {
                renderer.texture(&record(
                    handle,
                    flags,
                    width,
                    height,
                    d3d_format,
                    &noise(d3d_format, width, height),
                ));
            }
            assert_eq!(run_all(&mut renderer).len(), 1);
            let work = renderer.made_levels.counts.frame_most;
            assert_eq!(
                (work.batches, work.tail_textures),
                if per_level_only { (0, 0) } else { (1, 5) }
            );
            let error = pollster::block_on(scope.pop());
            assert!(error.is_none(), "{error:?}");
            (1..)
                .zip(textures)
                .map(|(handle, (d3d_format, ..))| {
                    levels_of(&renderer, handle, d3d_format)
                        .into_iter()
                        .map(|level| level.3)
                        .collect()
                })
                .collect()
        };
        let per_level = made(true, false);
        let batched = made(false, false);
        for (index, (want, got)) in per_level.iter().zip(&batched).enumerate() {
            for (level, (want, got)) in want.iter().zip(got).enumerate() {
                assert!(want == got, "texture {index} ({:?}): level {level} differs", textures[index]);
            }
        }
        let unpatched = made(false, true);
        let differ = per_level.iter().zip(&unpatched).filter(|(want, got)| want != got).count();
        println!("the encoder with no row offset: {differ} of 5 textures differ from the per-level path");
        assert!(differ > 0, "the null: the row offset changes no byte");
    }
}

#[cfg(test)]
pub(crate) mod tangent_pool_tests {
    use super::*;
    use crate::objects::Create;
    use crate::tangents::{pack, FVF_TANGENTS, TANGENT_BYTES};

    /// D3DFVF_XYZ | D3DFVF_NORMAL | D3DFVF_TEX1: 32 bytes, a layout with tangents.
    const PLAIN: u32 = 0x2 | 0x10 | 0x100;
    /// A skinned vertex (D3DFVF_XYZB4 | D3DFVF_LASTBETA_UBYTE4, the list's bit) with a normal
    /// and one coordinate set: 12 + 16 + 12 + 8 = 48 bytes.
    const SKINNED: u32 = FVF_INFLUENCES | 0x100C | 0x10 | 0x100;

    /// The backends of the tests: each test runs on both.
    const BACKENDS: [wgpu::Backends; 2] = [wgpu::Backends::VULKAN, wgpu::Backends::DX12];

    fn renderer(backend: wgpu::Backends) -> Renderer {
        let (mut renderer, _) = Renderer::new(
            backend,
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        renderer.pbr = true;
        renderer
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// A `GEOMETRY` record of the vertices `vertices` (each of `stride` bytes), a list of 6
    /// entries for each 4 vertices (two triangles of a quad), and the list of influences.
    fn record(handle: u32, fvf: u32, stride: u32, vertices: &[Vec<u8>], list: Option<&[u8]>) -> Vec<u8> {
        let quads = vertices.len() as u32 / 4;
        let mut bytes: Vec<u8> = [handle, 1, 0, fvf, stride, vertices.len() as u32, quads * 6, 0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        for vertex in vertices {
            assert_eq!(vertex.len(), stride as usize);
            bytes.extend(vertex);
        }
        for quad in 0..quads as u16 {
            bytes.extend([0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| (quad * 4 + i).to_le_bytes()));
        }
        if let Some(list) = list {
            bytes.extend((list.len() as u32 / crate::influences::ENTRY_BYTES as u32).to_le_bytes());
            bytes.extend(list);
        }
        bytes
    }

    /// The corners of quad `quad`: unit squares side by side along x in the plane z = 0, normal
    /// +z, u along +x, v along +y; along -y with `mirrored` (the bitangent sign -1).
    fn corners(quad: u32, mirrored: bool) -> [([f32; 3], [f32; 2]); 4] {
        let x0 = quad as f32;
        [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|[x, y]| {
            let v = if mirrored { 1.0 - y } else { y };
            ([x0 + x, y, 0.0], [x0 + x, v])
        })
    }

    /// The vertices of plain quads, one quad for each entry of `mirrored`, with a normal (32
    /// bytes) or without one (20 bytes: no tangents).
    fn plain(mirrored: &[bool], normal: bool) -> Vec<Vec<u8>> {
        let mut vertices = Vec::new();
        for (quad, &mirrored) in mirrored.iter().enumerate() {
            for (position, uv) in corners(quad as u32, mirrored) {
                let mut vertex = floats(&position);
                if normal {
                    vertex.extend(floats(&[0.0, 0.0, 1.0]));
                }
                vertex.extend(floats(&uv));
                vertices.push(vertex);
            }
        }
        vertices
    }

    /// The vertices of skinned quads: each vertex names one entry of the list (its own number)
    /// with the count 1.
    fn skinned(mirrored: &[bool]) -> Vec<Vec<u8>> {
        let mut vertices = Vec::new();
        for (quad, &mirrored) in mirrored.iter().enumerate() {
            for (position, uv) in corners(quad as u32, mirrored) {
                let entry = vertices.len() as f32;
                let mut vertex = floats(&position);
                vertex.extend(floats(&[entry, 1.0, 0.0]));
                vertex.extend([0u8; 4]);
                vertex.extend(floats(&[0.0, 0.0, 1.0]));
                vertex.extend(floats(&uv));
                vertices.push(vertex);
            }
        }
        vertices
    }

    /// One entry (bone 0, weight 1) for each vertex.
    fn list(vertices: usize) -> Vec<u8> {
        (0..vertices)
            .flat_map(|_| [0u32.to_le_bytes(), 1.0f32.to_le_bytes()].concat())
            .collect()
    }

    /// The bytes of the geometry's vertices in its range of the pool, read back from the GPU
    /// after the writes and the commands of the renderer that wait.
    fn pool_bytes(renderer: &Renderer, handle: u32) -> Vec<u8> {
        let range = renderer.geometries[&handle]
            .vertex_range
            .as_ref()
            .expect("a range of the pool");
        let readback = renderer.device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("tangent pool test readback"),
            size: range.size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = renderer
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&range.buffer, range.offset, &readback, 0, range.size);
        let mut buffers: Vec<wgpu::CommandBuffer> = renderer.commands.0.borrow_mut().drain(..).collect();
        buffers.push(encoder.finish());
        renderer.queue.submit(buffers);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.expect("the readback maps"));
        renderer
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the device waits");
        let bytes = readback.slice(..).get_mapped_range().expect("the readback").to_vec();
        readback.unmap();
        bytes
    }

    /// The tangent word of each vertex in the pool, for a geometry that a normal map uses: the last
    /// word of the pool's stride, where the vertex attribute of location 14 reads it
    /// (`d3d::attributes`).
    fn tangent_words(renderer: &mut Renderer, handle: u32) -> Vec<u32> {
        renderer.use_tangents(handle);
        pool_words(renderer, handle)
    }

    /// The same words, with no new use of the geometry.
    fn pool_words(renderer: &mut Renderer, handle: u32) -> Vec<u32> {
        renderer.flush_tangents();
        let stride = renderer.geometries[&handle].stride as usize;
        pool_bytes(renderer, handle)
            .chunks_exact(stride)
            .map(|vertex| u32::from_le_bytes(vertex[stride - 4..].try_into().unwrap()))
            .collect()
    }

    /// The game's part of each vertex in the pool, without its tangent.
    fn game_parts(renderer: &Renderer, handle: u32) -> Vec<Vec<u8>> {
        let geometry = &renderer.geometries[&handle];
        let (stride, game) = (geometry.stride as usize, geometry.game_stride as usize);
        pool_bytes(renderer, handle)
            .chunks_exact(stride)
            .map(|vertex| vertex[..game].to_vec())
            .collect()
    }

    /// The tangent words of plain quads (vertices of 32 bytes).
    pub(crate) fn quad_tangents(backend: wgpu::Backends, vertices: &[Vec<u8>]) -> Vec<u32> {
        let mut renderer = renderer(backend);
        renderer.geometry(&record(1, PLAIN, 32, vertices, None));
        tangent_words(&mut renderer, 1)
    }

    fn up() -> u32 {
        pack([1.0, 0.0, 0.0], 1.0)
    }

    fn down() -> u32 {
        pack([1.0, 0.0, 0.0], -1.0)
    }

    /// Verdict 1029 C2: every write of a geometry's vertices writes the tangents with them. A new
    /// version with the same layout goes into the same ranges (the game's update), and a new
    /// layout takes new ranges (the move). After each, each vertex reads its own tangent: the
    /// quads alternate the bitangent's sign, so a vertex that read another quad's tangent shows.
    /// The geometries without tangents (no normal) have the game's stride and no bit. Needs a
    /// GPU: `cargo test -p nirender-host -- --ignored tangent_pool --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn tangent_pool_each_vertex_reads_its_own_tangent_after_an_update_and_after_a_move() {
        for backend in BACKENDS {
            let mut renderer = renderer(backend);
            assert!(!renderer.geometry(&record(9, 0x2 | 0x100, 20, &plain(&[false; 3], false), None)));
            let first = plain(&[false, true], true);
            assert!(!renderer.geometry(&record(1, PLAIN, 32, &first, None)));
            let geometry = &renderer.geometries[&1];
            assert_eq!(
                (geometry.fvf, geometry.stride, geometry.game_stride),
                (PLAIN | FVF_TANGENTS, 36, 32)
            );
            assert_eq!(renderer.geometries[&9].fvf & FVF_TANGENTS, 0, "no normal, no tangents");
            assert_eq!(renderer.geometries[&9].stride, 20);
            let base = renderer.geometries[&1].base_vertex;
            assert_eq!(
                renderer.geometries[&1].vertex_range.as_ref().unwrap().offset,
                base as u64 * 36,
                "the base vertex counts vertices of the pool's stride"
            );
            assert_eq!(tangent_words(&mut renderer, 1), [[up(); 4], [down(); 4]].concat());
            assert_eq!(game_parts(&renderer, 1), first);

            // The game's update: the same layout, the signs the other way. The same ranges.
            let update = plain(&[true, false], true);
            assert!(renderer.geometry(&record(1, PLAIN, 32, &update, None)));
            assert_eq!(renderer.geometries[&1].base_vertex, base);
            assert_eq!(tangent_words(&mut renderer, 1), [[down(); 4], [up(); 4]].concat());
            assert_eq!(game_parts(&renderer, 1), update);

            // The move: another layout (three quads), after a geometry that took vertices.
            assert!(!renderer.geometry(&record(8, 0x2 | 0x100, 20, &plain(&[false; 3], false), None)));
            let moved = plain(&[false, true, false], true);
            assert!(!renderer.geometry(&record(1, PLAIN, 32, &moved, None)));
            assert_ne!(renderer.geometries[&1].base_vertex, base, "new ranges");
            assert_eq!(tangent_words(&mut renderer, 1), [[up(); 4], [down(); 4], [up(); 4]].concat());
            assert_eq!(game_parts(&renderer, 1), moved);

            // The null: with PBR off no geometry gets tangents, and the pool keeps the game's stride.
            renderer.pbr = false;
            assert!(!renderer.geometry(&record(2, PLAIN, 32, &first, None)));
            assert_eq!((renderer.geometries[&2].fvf, renderer.geometries[&2].stride), (PLAIN, 32));
        }
    }

    /// W890: a geometry that no normal map uses gets no tangents, also when the game sends it
    /// again. The first use makes them, once; after it, each new version gets its own, in the same
    /// ranges and in new ones. Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn tangent_pool_only_a_geometry_that_a_normal_map_uses_gets_tangents() {
        for backend in BACKENDS {
            let mut renderer = renderer(backend);
            let (one, other) = (plain(&[false], true), plain(&[true], true));
            for vertices in [&one, &other, &one] {
                renderer.geometry(&record(1, PLAIN, 32, vertices, None));
                assert_eq!(pool_words(&mut renderer, 1), [0; 4]);
            }
            assert!(renderer.tangents.is_none(), "no pass, so no GPU object");

            for _ in 0..2 {
                renderer.use_tangents(1);
                assert_eq!(pool_words(&mut renderer, 1), [up(); 4]);
                assert_eq!(renderer.counts.tangent_geometries, 1);
            }
            assert!(renderer.geometry(&record(1, PLAIN, 32, &other, None)), "in place");
            assert_eq!(pool_words(&mut renderer, 1), [down(); 4]);
            assert!(!renderer.geometry(&record(1, PLAIN, 32, &plain(&[true, false], true), None)));
            assert_eq!(pool_words(&mut renderer, 1), [[down(); 4], [up(); 4]].concat());
            assert_eq!(renderer.counts.tangent_geometries, 3);
        }
    }

    /// A curved sheet of `SIDE` x `SIDE` vertices with skewed coordinates, as a list or as one
    /// strip for each row: its record, and for each vertex the way in which u grows on the
    /// sheet, at a right angle to the normal.
    fn sheet(handle: u32, strips: bool) -> (Vec<u8>, Vec<[f32; 3]>) {
        const SIDE: u16 = 40;
        let unit = |v: [f32; 3]| {
            let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.map(|x| x / length)
        };
        let (mut vertices, mut ways) = (Vec::new(), Vec::new());
        for (row, column) in (0..SIDE).flat_map(|row| (0..SIDE).map(move |column| (row, column))) {
            let (x, y) = (f32::from(column) * 0.1, f32::from(row) * 0.1);
            // z = sin(x) + cos(y) / 2; u = x, v = 0.5 y + 0.3 x: along u, y falls by 0.6.
            let (z_x, z_y) = (x.cos(), -0.5 * y.sin());
            vertices.extend(floats(&[x, y, x.sin() + 0.5 * y.cos()]));
            vertices.extend(floats(&unit([-z_x, -z_y, 1.0])));
            vertices.extend(floats(&[x, 0.5 * y + 0.3 * x]));
            ways.push(unit([1.0, -0.6, z_x - 0.6 * z_y]));
        }
        let mut indexes: Vec<u16> = Vec::new();
        for row in 0..SIDE - 1 {
            let corner = |column: u16| [row * SIDE + column, (row + 1) * SIDE + column];
            if strips {
                indexes.extend((0..SIDE).flat_map(corner));
            } else {
                for column in 0..SIDE - 1 {
                    let ([a, d], [b, c]) = (corner(column), corner(column + 1));
                    indexes.extend([a, b, c, a, c, d]);
                }
            }
        }
        let lengths = vec![SIDE * 2; if strips { usize::from(SIDE) - 1 } else { 0 }];
        let words = [
            handle,
            1,
            0,
            PLAIN,
            32,
            u32::from(SIDE * SIDE),
            indexes.len() as u32,
            lengths.len() as u32,
        ];
        let mut record: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        record.extend(lengths.iter().flat_map(|length| length.to_le_bytes()));
        record.resize(record.len().next_multiple_of(4), 0);
        record.extend(vertices);
        record.extend(indexes.iter().flat_map(|index| index.to_le_bytes()));
        (record, ways)
    }

    /// The tangents of a curved sheet follow the way in which u grows on it, within 2 degrees in
    /// the sheet and 5 at its edge, as a list and as strips, in one pass with a geometry
    /// before them. Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn tangent_pool_the_tangents_of_a_curved_sheet_follow_u() {
        for backend in BACKENDS {
            let mut renderer = renderer(backend);
            renderer.geometry(&record(9, PLAIN, 32, &plain(&[true], true), None));
            let sheets = [(1, false), (2, true)].map(|(handle, strips)| {
                let (record, ways) = sheet(handle, strips);
                renderer.geometry(&record);
                (handle, ways)
            });
            for (handle, ways) in sheets {
                let words = tangent_words(&mut renderer, handle);
                assert_eq!(words.len(), ways.len());
                for (i, (word, way)) in words.iter().zip(&ways).enumerate() {
                    let [x, y, z, sign] = word.to_le_bytes().map(|b| f32::from(b as i8) / 127.0);
                    let cos = x * way[0] + y * way[1] + z * way[2];
                    let edge = [i / 40, i % 40].iter().any(|&at| at == 0 || at == 39);
                    let least = if edge { 5.0f32 } else { 2.0 }.to_radians().cos() - 0.006;
                    assert!(cos > least, "{backend:?}, geometry {handle}, vertex {i}: {cos}");
                    assert_eq!(sign, 1.0, "vertex {i}");
                }
            }
            assert_eq!(tangent_words(&mut renderer, 9), [down(); 4]);
            assert_eq!(renderer.counts.tangent_geometries, 3);
        }
    }

    /// A vertex of no triangle, and one of a triangle that names a vertex twice, get no tangent;
    /// a geometry that went before the pass is left out of it. Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn tangent_pool_a_vertex_of_no_triangle_and_a_gone_geometry_get_none() {
        for backend in BACKENDS {
            let mut renderer = renderer(backend);
            let mut bytes = record(1, PLAIN, 32, &plain(&[false, false], true), None);
            let second_quad = bytes.len() - 12;
            for (at, index) in bytes[second_quad..].chunks_exact_mut(2).zip([4u16, 4, 5, 6, 7, 6]) {
                at.copy_from_slice(&index.to_le_bytes());
            }
            renderer.geometry(&bytes);
            renderer.geometry(&record(2, PLAIN, 32, &plain(&[false], true), None));
            renderer.use_tangents(2);
            renderer.geometries.remove(&2);
            assert_eq!(tangent_words(&mut renderer, 1), [[up(); 4], [0; 4]].concat());
            assert_eq!(renderer.counts.tangent_geometries, 1);
        }
    }

    /// Verdict 1029 C1: the morph writes the positions with the pool's stride, and the
    /// tangents, the normals and the coordinates stay. One target, weight 1: the positions
    /// become the target's (the record's moved by 2 along z). Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn tangent_pool_a_morph_moves_the_positions_and_keeps_the_tangents() {
        for backend in BACKENDS {
            let mut renderer = renderer(backend);
            assert!(!renderer.geometry(&record(9, 0x2 | 0x100, 20, &plain(&[false; 2], false), None)));
            let vertices = plain(&[false, true], true);
            assert!(!renderer.geometry(&record(1, PLAIN, 32, &vertices, None)));
            let tangents = tangent_words(&mut renderer, 1);
            let target: Vec<f32> = vertices
                .iter()
                .flat_map(|vertex| {
                    let p: Vec<f32> = vertex[..12]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b))
                        .collect();
                    [p[0], p[1], p[2] + 2.0]
                })
                .collect();
            let mut targets: Vec<u8> = [1u32, 1, 1, vertices.len() as u32]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect();
            targets.extend(floats(&target));
            renderer.morph_targets(&targets);
            let mut weights: Vec<u8> = [1u32, 1, 1].iter().flat_map(|w| w.to_le_bytes()).collect();
            weights.extend(1.0f32.to_le_bytes());
            renderer.morph_weights(&weights);
            assert_eq!(renderer.morph_counts(), (1, 0), "the morph step was made");
            renderer.flush_morphs();

            let parts = game_parts(&renderer, 1);
            for (i, (part, vertex)) in parts.iter().zip(&vertices).enumerate() {
                assert_eq!(
                    &part[..12],
                    &floats(&target[i * 3..i * 3 + 3])[..],
                    "the position of vertex {i}"
                );
                assert_eq!(&part[12..], &vertex[12..], "the normal and the coordinate of vertex {i}");
            }
            assert_eq!(tangent_words(&mut renderer, 1), tangents, "the tangents stay");
            // The null: the morph changed the positions.
            assert_ne!(parts, vertices);
        }
    }

    /// The Reviewer's addition to verdict 1029: a skinned geometry with tangents. The moves of
    /// the influences read the game's stride, then the tangents are appended: each vertex names
    /// its entries moved by the first entry of its list, and reads its own tangent. The first
    /// skinned geometry takes the start of the list, so the second one's move is not 0. Needs a
    /// GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn tangent_pool_a_skinned_geometry_keeps_its_moved_weights_and_its_tangents() {
        for backend in BACKENDS {
            let mut renderer = renderer(backend);
            let first = skinned(&[false]);
            assert!(!renderer.geometry(&record(7, SKINNED, 48, &first, Some(&list(4)))));
            let vertices = skinned(&[true, false]);
            assert!(!renderer.geometry(&record(1, SKINNED, 48, &vertices, Some(&list(8)))));
            let geometry = &renderer.geometries[&1];
            assert_eq!(
                (geometry.fvf, geometry.stride, geometry.game_stride),
                (SKINNED | FVF_TANGENTS, 48 + TANGENT_BYTES, 48)
            );
            let list_first = (geometry.influence_range.unwrap().0 / crate::influences::ENTRY_BYTES) as f32;
            assert_ne!(list_first, 0.0, "the list of the second geometry is moved");

            let parts = game_parts(&renderer, 1);
            for (i, (part, vertex)) in parts.iter().zip(&vertices).enumerate() {
                let named = f32::from_le_bytes(part[12..16].try_into().unwrap());
                assert_eq!(named, i as f32 + list_first, "the first entry of vertex {i}");
                assert_eq!(&part[16..], &vertex[16..], "the rest of vertex {i}");
                assert_eq!(&part[..12], &vertex[..12], "the position of vertex {i}");
            }
            assert_eq!(tangent_words(&mut renderer, 1), [[down(); 4], [up(); 4]].concat());
        }
    }

    /// The world pipelines of the vertices with tangents: a plain and a skinned layout. The
    /// tangent is the 15th vertex input of 16 (wgpu's default limit); a layout with no tangent
    /// gets it from the buffer of defaults. Each key builds with no error of the device. Needs a
    /// GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn tangent_pool_the_world_pipelines_of_the_vertices_with_tangents_build() {
        for backend in BACKENDS {
            let renderer = renderer(backend);
            let first = crate::stage_shaders::first_world_key(renderer.samples);
            for (fvf, stride) in [
                (PLAIN | FVF_TANGENTS, 32 + TANGENT_BYTES),
                (SKINNED | FVF_TANGENTS, 48 + TANGENT_BYTES),
                (PLAIN, 32),
                (SKINNED, 48),
            ] {
                let key = PipelineKey { fvf, stride, ..first };
                let (pipeline, error) = renderer
                    .maker
                    .guarded_build(key, &renderer.shader, &[], Making::GeneralPipeline);
                assert_eq!(error, None, "{fvf:#x}, {stride}");
                assert!(pipeline.is_some(), "{fvf:#x}, {stride}");
            }
        }
    }
}

#[cfg(test)]
mod frame_layout_tests {
    use super::frame_layout_entries;

    /// The storage buffers of the frame group that `stage` sees.
    fn storage_buffers(stage: wgpu::ShaderStages) -> u32 {
        let storage = |entry: &&wgpu::BindGroupLayoutEntry| {
            matches!(
                entry.ty,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { .. },
                    ..
                }
            )
        };
        frame_layout_entries()
            .iter()
            .filter(|entry| entry.visibility.contains(stage))
            .filter(storage)
            .count() as u32
    }

    /// The frame group keeps the storage buffers of each stage in the limit that the request asks
    /// for (W811, verdict 1198 L3). The land grid (binding 15) is for the fragment stage only, so
    /// the vertex stage keeps its 8. The world pipeline's other group, the textures and the
    /// samplers, has no storage buffer.
    #[test]
    fn the_frame_group_keeps_the_storage_buffers_of_each_stage_in_the_limit() {
        let limit = crate::request::fixed_limits().max_storage_buffers_per_shader_stage;
        let vertex = storage_buffers(wgpu::ShaderStages::VERTEX);
        let fragment = storage_buffers(wgpu::ShaderStages::FRAGMENT);
        assert!(
            vertex <= limit && fragment <= limit,
            "vertex {vertex}, fragment {fragment}, limit {limit}"
        );
        assert_eq!((vertex, fragment), (8, 7));

        let entries = frame_layout_entries();
        let grid = entries.iter().find(|entry| entry.binding == 15).unwrap();
        assert_eq!(grid.visibility, wgpu::ShaderStages::FRAGMENT);
        assert!(matches!(
            grid.ty,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                ..
            }
        ));
    }
}
