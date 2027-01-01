//! The tangents of the vertices of a shape, for the frame of its normal map (W767).
//!
//! The PBR shader turns the value of a normal map into the surface's frame: the tangent (the
//! way in which the coordinate u of stage 0 grows), the bitangent (the way in which v grows) and
//! the normal. Without tangents it takes that frame from the screen derivatives, which are the
//! same for each block of 2 x 2 pixels. With the tangents of this module the frame is smooth
//! across each triangle.
//!
//! - The tangents come from the positions, the normals and coordinate set 0 of the vertices, and
//!   from the triangles of the index list or of the strips, while the PBR maps are on
//!   (`Renderer::pbr`): once for each record of a geometry that a draw with a normal map uses
//!   (`Renderer::use_tangents`), and at its first such draw.
//! - A compute pass before the frame's draws makes them, in the pool's vertices
//!   ([`TangentPass`]). Each triangle adds its directions to its three vertices, by the angle of
//!   its corner, as the Mikkelsen tangent space does; then each vertex takes its sum. The sums are
//!   whole numbers, so the order of the triangles does not change them.
//! - A tangent is packed as Snorm8x4 in a u32: x, y, z of the direction, and in w the sign of
//!   the bitangent (+1 when the bitangent is cross(normal, tangent), -1 when it is the other
//!   way: the coordinates are mirrored). A vertex with no tangent gets 0: the shader then keeps
//!   the derivative frame.
//! - A limit: a morph (`morph.rs`) moves the positions only, so the tangents stay those of the
//!   record, as the normals do (verdict 1031 N2). The pass runs before the morphs of a frame. A
//!   geometry that gets its first normal map after a morph takes them from the moved positions.

use rustc_hash::FxHashMap;

use crate::d3d;
use crate::data::Geometry;
use crate::extension::FrameCommands;
use crate::objects::Create;

/// The places of the values of a vertex that the tangents need, in bytes from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Layout {
    pub(crate) stride: usize,
    pub(crate) normal: usize,
    pub(crate) coordinate: usize,
}

impl Layout {
    /// The layout of a flexible vertex format, or [`None`] for a format with no normal or no
    /// coordinate set (lines, screen polygons, transformed vertices).
    pub(crate) fn of(fvf: u32, stride: u32) -> Option<Layout> {
        let attributes = d3d::attributes(fvf, stride)?;
        let at = |location: u32| attributes.iter().find(|a| a.location == location).map(|a| a.offset as usize);
        let layout = Layout {
            stride: stride as usize,
            normal: at(1)?,
            coordinate: at(3)?,
        };
        (layout.coordinate + 8 <= layout.stride && layout.normal + 12 <= layout.stride && layout.stride.is_multiple_of(4))
            .then_some(layout)
    }
}

/// Packs a tangent and the sign of its bitangent as Snorm8x4: x in the low byte. WGSL's
/// `unpack4x8snorm` reads it. The tests' form of the shader's `pack4x8snorm`.
#[cfg(test)]
pub(crate) fn pack(tangent: [f32; 3], sign: f32) -> u32 {
    let byte = |value: f32| (value.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8;
    u32::from_le_bytes([byte(tangent[0]), byte(tangent[1]), byte(tangent[2]), byte(sign)])
}

/// The bit of a geometry's vertex format when its vertices in the pool end with a tangent
/// (verdict 1029). It is above the bits of a real format, as
/// [`crate::influences::FVF_INFLUENCES`] is: the plugin writes no sizes of coordinate sets.
pub(crate) const FVF_TANGENTS: u32 = 0x2000_0000;
/// The bytes that a tangent adds to a vertex in the pool: one packed word (`pack`).
pub(crate) const TANGENT_BYTES: u32 = 4;
/// The shader location of the tangent (`VertexIn::tangent` in `shader.wgsl`).
pub(crate) const TANGENT_LOCATION: u32 = 14;

/// The vertices of a geometry as the pool holds them: the record's vertices (of the game's
/// `stride`) as they are, or `with_tangents`, each with a word of 0 after it, where the pass
/// writes the tangent. This is the last change of the vertices on the CPU: the moves of the
/// influences read the game's stride before it.
pub(crate) fn pool_vertices(vertices: &[u8], stride: u32, with_tangents: bool) -> std::borrow::Cow<'_, [u8]> {
    if !with_tangents {
        return vertices.into();
    }
    let stride = stride as usize;
    let mut out = Vec::with_capacity(vertices.len() / stride * (stride + TANGENT_BYTES as usize));
    for vertex in vertices.chunks_exact(stride) {
        out.extend_from_slice(vertex);
        out.extend_from_slice(&[0; TANGENT_BYTES as usize]);
    }
    out.into()
}

const SHADER: &str = r#"
// The triangles of one list or of one strip of a geometry.
struct Run {
    // The words of the pool's vertices: the first vertex, the stride, and the places of the
    // normal and of the coordinate in a vertex.
    first_word: u32,
    stride: u32,
    normal: u32,
    coordinate: u32,
    vertices: u32,
    // The place of the geometry's first vertex in the sums.
    first_sum: u32,
    // The first index in the pool, and 1 for a strip.
    first_index: u32,
    strip: u32,
}

// The work of one workgroup: triangles or vertices of a run.
struct Work {
    run: u32,
    first: u32,
    count: u32,
    unused: u32,
}

@group(0) @binding(0) var<storage, read_write> vertices: array<u32>;
@group(0) @binding(1) var<storage, read> indexes: array<u32>;
@group(0) @binding(2) var<storage, read> runs: array<Run>;
@group(0) @binding(3) var<storage, read> works: array<Work>;
// For each vertex the sum of its tangents and of its bitangents.
@group(0) @binding(4) var<storage, read_write> sums: array<atomic<i32>>;

// The sums count in steps of 1 / UNIT. A corner adds at most pi, so 10000 triangles of one
// vertex fit.
const UNIT = 65536.0;

fn three(at: u32) -> vec3f {
    return bitcast<vec3f>(vec3u(vertices[at], vertices[at + 1u], vertices[at + 2u]));
}

fn index(at: u32) -> u32 {
    return extractBits(indexes[at / 2u], (at % 2u) * 16u, 16u);
}

// `v` with the length 1, or 0 when it is too short to have a direction.
fn direction(v: vec3f) -> vec3f {
    let size = length(v);
    if (size > 1e-12) {
        return v / size;
    }
    return vec3f(0.0);
}

// The direction of `v` at a right angle to the unit `normal`.
fn across(v: vec3f, normal: vec3f) -> vec3f {
    return direction(v - normal * dot(normal, v));
}

fn add(run: Run, vertex: u32, u_way: vec3f, v_way: vec3f, edge_1: vec3f, edge_2: vec3f) {
    let normal = direction(three(run.first_word + vertex * run.stride + run.normal));
    let angle = acos(clamp(dot(across(edge_1, normal), across(edge_2, normal)), -1.0, 1.0));
    let tangent = vec3i(round(across(u_way, normal) * angle * UNIT));
    let bitangent = vec3i(round(across(v_way, normal) * angle * UNIT));
    let at = (run.first_sum + vertex) * 6u;
    for (var i = 0u; i < 3u; i++) {
        atomicAdd(&sums[at + i], tangent[i]);
        atomicAdd(&sums[at + 3u + i], bitangent[i]);
    }
}

@compute @workgroup_size(64)
fn add_triangles(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) local: u32) {
    let work = works[group.x];
    if (local >= work.count) {
        return;
    }
    let run = runs[work.run];
    let triangle = work.first + local;
    let at = run.first_index + select(triangle * 3u, triangle, run.strip == 1u);
    // The odd triangles of a strip have the other winding.
    let turned = run.strip == 1u && triangle % 2u == 1u;
    let a = index(at + u32(turned));
    let b = index(at + u32(!turned));
    let c = index(at + 2u);
    if (a == b || b == c || a == c || max(a, max(b, c)) >= run.vertices) {
        return;
    }
    let at_a = run.first_word + a * run.stride;
    let at_b = run.first_word + b * run.stride;
    let at_c = run.first_word + c * run.stride;
    let ab = three(at_b) - three(at_a);
    let ac = three(at_c) - three(at_a);
    let uv_a = coordinate(at_a + run.coordinate);
    let uv_ab = coordinate(at_b + run.coordinate) - uv_a;
    let uv_ac = coordinate(at_c + run.coordinate) - uv_a;
    let area = uv_ab.x * uv_ac.y - uv_ac.x * uv_ab.y;
    // The negation refuses an area that is not a number too.
    if (!(abs(area) > 1e-12)) {
        return;
    }
    // The ways in which u and v grow.
    let u_way = (ab * uv_ac.y - ac * uv_ab.y) * sign(area);
    let v_way = (ac * uv_ab.x - ab * uv_ac.x) * sign(area);
    let bc = ac - ab;
    add(run, a, u_way, v_way, ab, ac);
    add(run, b, u_way, v_way, bc, -ab);
    add(run, c, u_way, v_way, -ac, -bc);
}

fn coordinate(at: u32) -> vec2f {
    return bitcast<vec2f>(vec2u(vertices[at], vertices[at + 1u]));
}

fn sum(at: u32) -> vec3f {
    return vec3f(vec3i(atomicLoad(&sums[at]), atomicLoad(&sums[at + 1u]), atomicLoad(&sums[at + 2u]))) / UNIT;
}

@compute @workgroup_size(64)
fn take_sums(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) local: u32) {
    let work = works[group.x];
    if (local >= work.count) {
        return;
    }
    let run = runs[work.run];
    let vertex = work.first + local;
    let at = run.first_word + vertex * run.stride;
    let normal = direction(three(at + run.normal));
    let summed = sum((run.first_sum + vertex) * 6u);
    let flat = summed - normal * dot(normal, summed);
    // The directions of the triangles cancel, or no triangle has the vertex: no tangent.
    var word = 0u;
    if (length(flat) > 0.001) {
        let tangent = normalize(flat);
        let bitangent = sum((run.first_sum + vertex) * 6u + 3u);
        let side = select(1.0, -1.0, dot(cross(normal, tangent), bitangent) < 0.0);
        word = pack4x8snorm(vec4f(tangent, side));
    }
    vertices[at + run.stride - 1u] = word;
}
"#;

/// The triangles or the vertices of a workgroup.
const GROUP: u32 = 64;
/// The bytes of a vertex in the sums: two directions of three words.
const SUM_BYTES: u64 = 24;

/// The shader's `Run`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Run {
    first_word: u32,
    stride: u32,
    normal: u32,
    coordinate: u32,
    vertices: u32,
    first_sum: u32,
    first_index: u32,
    strip: u32,
}

/// The shader's `Work`: `[run, first, count, 0]`.
type Work = [u32; 4];

/// The work of the geometries of one pair of pool chunks.
struct Batch<'a> {
    vertex: &'a wgpu::Buffer,
    index: &'a wgpu::Buffer,
    triangles: Vec<Work>,
    vertices: Vec<Work>,
}

/// Splits `count` triangles or vertices of a run into workgroups.
fn split(works: &mut Vec<Work>, run: usize, count: u32) {
    works.extend(
        (0..count)
            .step_by(GROUP as usize)
            .map(|first| [run as u32, first, GROUP.min(count - first), 0]),
    );
}

/// The compute pass that makes the tangents of the geometries that wait since the last one. All of them share two dispatches for each pair of pool chunks.
pub(crate) struct TangentPass {
    layout: wgpu::BindGroupLayout,
    add_triangles: wgpu::ComputePipeline,
    take_sums: wgpu::ComputePipeline,
    sums: Option<wgpu::Buffer>,
    /// The handles of the geometries to do. The pass reads the rest from the geometry that has the
    /// handle then, so one that went or moved in between is no fault.
    waiting: Vec<u32>,
}

impl TangentPass {
    pub(crate) fn new(device: &wgpu::Device) -> TangentPass {
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tangents"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entry = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tangents"),
            entries: &[
                entry(0, false),
                entry(1, true),
                entry(2, true),
                entry(3, true),
                entry(4, false),
            ],
        });
        let pipeline_layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tangents"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let _long = crate::LongStep::begin();
        let pipeline = |entry_point: &str| {
            device.counted_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        TangentPass {
            add_triangles: pipeline("add_triangles"),
            take_sums: pipeline("take_sums"),
            layout,
            sums: None,
            waiting: Vec::new(),
        }
    }

    /// The vertices of the geometry `handle` are new: the next pass makes their tangents.
    pub(crate) fn want(&mut self, handle: u32) {
        self.waiting.push(handle);
    }

    /// Records the pass of the waiting geometries into the frame's commands. Returns the
    /// geometries and the vertices that it does.
    pub(crate) fn flush(
        &mut self,
        device: &wgpu::Device,
        commands: &FrameCommands,
        geometries: &FxHashMap<u32, Geometry>,
    ) -> (u32, u64) {
        if self.waiting.is_empty() {
            return (0, 0);
        }
        self.waiting.sort_unstable();
        self.waiting.dedup();
        let most_bytes = device.limits().max_storage_buffer_binding_size;
        let mut runs: Vec<Run> = Vec::new();
        let mut batches: Vec<Batch> = Vec::new();
        let (mut done, mut all_vertices) = (0, 0u32);
        for handle in self.waiting.drain(..) {
            let Some(geometry) = geometries.get(&handle).filter(|g| g.fvf & FVF_TANGENTS != 0) else {
                continue;
            };
            let (Some(range), Some(layout)) = (
                geometry.vertex_range.as_ref(),
                Layout::of(geometry.fvf & !FVF_TANGENTS, geometry.game_stride),
            ) else {
                continue;
            };
            let vertices = (range.size / u64::from(geometry.stride)) as u32;
            // Past a limit of the device the geometry keeps its words of 0: no tangents.
            if geometry.vertex.size().max(geometry.index.size()) > most_bytes
                || u64::from(all_vertices + vertices) * SUM_BYTES > most_bytes
            {
                continue;
            }
            let at = batches
                .iter()
                .position(|b| *b.vertex == *geometry.vertex && *b.index == *geometry.index)
                .unwrap_or_else(|| {
                    batches.push(Batch {
                        vertex: &geometry.vertex,
                        index: &geometry.index,
                        triangles: Vec::new(),
                        vertices: Vec::new(),
                    });
                    batches.len() - 1
                });
            let batch = &mut batches[at];
            let list = Run {
                first_word: geometry.base_vertex as u32 * (geometry.stride / 4),
                stride: geometry.stride / 4,
                normal: layout.normal as u32 / 4,
                coordinate: layout.coordinate as u32 / 4,
                vertices,
                first_sum: all_vertices,
                first_index: geometry.first_index,
                strip: 0,
            };
            split(&mut batch.vertices, runs.len(), vertices);
            if geometry.strips.is_empty() {
                split(&mut batch.triangles, runs.len(), geometry.entries / 3);
                runs.push(list);
            }
            let mut start = 0;
            for &length in &geometry.strips {
                let length = u32::from(length).min(geometry.entries - start);
                split(&mut batch.triangles, runs.len(), length.saturating_sub(2));
                runs.push(Run {
                    first_index: geometry.first_index + start,
                    strip: 1,
                    ..list
                });
                start += length;
            }
            done += 1;
            all_vertices += vertices;
        }
        if all_vertices == 0 {
            return (0, 0);
        }

        let sums_bytes = u64::from(all_vertices) * SUM_BYTES;
        if self.sums.as_ref().is_none_or(|sums| sums.size() < sums_bytes) {
            self.sums = Some(device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("tangents, the sums"),
                size: sums_bytes.next_power_of_two().min(most_bytes),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let sums = self.sums.as_ref().expect("made above");
        // Buffers of this pass alone: a frame can have more than one pass in its one submit.
        let table = |label, contents: &[u8]| {
            device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        let runs = table("tangents, the runs", bytemuck::cast_slice(&runs));
        let most_groups = device.limits().max_compute_workgroups_per_dimension as usize;
        let dispatches = |batch: &Batch, works: &[Work]| -> Vec<(wgpu::BindGroup, u32)> {
            works
                .chunks(most_groups)
                .map(|works| {
                    let table = table("tangents, the work", bytemuck::cast_slice(works));
                    let buffers = [batch.vertex, batch.index, &runs, &table, sums];
                    let entries: Vec<wgpu::BindGroupEntry> = (0..)
                        .zip(buffers)
                        .map(|(binding, buffer)| wgpu::BindGroupEntry {
                            binding,
                            resource: buffer.as_entire_binding(),
                        })
                        .collect();
                    let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tangents"),
                        layout: &self.layout,
                        entries: &entries,
                    });
                    (group, works.len() as u32)
                })
                .collect()
        };
        let triangles: Vec<_> = batches.iter().flat_map(|b| dispatches(b, &b.triangles)).collect();
        let vertices: Vec<_> = batches.iter().flat_map(|b| dispatches(b, &b.vertices)).collect();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tangents") });
        encoder.clear_buffer(sums, 0, Some(sums_bytes));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("tangents"),
                timestamp_writes: None,
            });
            for (pipeline, dispatches) in [(&self.add_triangles, &triangles), (&self.take_sums, &vertices)] {
                pass.set_pipeline(pipeline);
                for (group, groups) in dispatches {
                    pass.set_bind_group(0, group, &[]);
                    pass.dispatch_workgroups(*groups, 1, 1);
                }
            }
        }
        commands.defer(encoder.finish());
        (done, u64::from(all_vertices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_has_the_fields_of_its_wgsl() {
        use crate::data::tests::{fields, fields_of};
        let module = crate::parse_wgsl("tangents", SHADER);
        let run = fields!(Run: first_word stride normal coordinate vertices first_sum first_index strip);
        assert_eq!(fields_of(&module, "Run"), run);
    }

    /// The FVF of a vertex with a position, a normal and one coordinate set: 32 bytes.
    const FVF: u32 = 0x2 | 0x10 | 0x100;

    fn layout() -> Layout {
        Layout::of(FVF, 32).unwrap()
    }

    #[test]
    fn the_layout_needs_a_normal_and_a_coordinate_set() {
        assert_eq!(
            layout(),
            Layout {
                stride: 32,
                normal: 12,
                coordinate: 24
            }
        );
        assert_eq!(Layout::of(0x2 | 0x100, 20), None, "no normal");
        assert_eq!(Layout::of(0x2 | 0x10, 24), None, "no coordinate set");
        assert_eq!(Layout::of(0x4 | 0x100, 24), None, "transformed vertices");
    }

    #[test]
    fn the_tangent_shader_is_valid_wgsl() {
        crate::assert_wgsl("tangents", SHADER);
    }

    #[test]
    fn the_work_is_split_into_groups_of_64() {
        let mut works = Vec::new();
        split(&mut works, 3, 0);
        split(&mut works, 4, 130);
        assert_eq!(works, [[4, 0, 64, 0], [4, 64, 64, 0], [4, 128, 2, 0]]);
    }

    /// Each vertex of the pool is the game's vertex and then the word of its tangent; the
    /// attribute of the tangent is the last word of the pool's stride.
    #[test]
    fn each_vertex_of_the_pool_ends_with_the_word_of_its_tangent() {
        let bytes: Vec<u8> = (1..=128).collect();
        let pool = pool_vertices(&bytes, 32, true);
        assert_eq!(pool.len(), 4 * 36);
        for (i, vertex) in pool.as_chunks::<36>().0.iter().enumerate() {
            assert_eq!(&vertex[..32], &bytes[i * 32..i * 32 + 32], "vertex {i}");
            assert_eq!(&vertex[32..], &[0; 4], "vertex {i}");
        }
        assert_eq!(&*pool_vertices(&bytes, 32, false), &bytes[..]);
        let attributes = d3d::attributes(FVF | FVF_TANGENTS, 32 + TANGENT_BYTES).unwrap();
        let tangent = attributes.iter().find(|a| a.location == TANGENT_LOCATION).unwrap();
        assert_eq!((tangent.offset, tangent.format), (32, wgpu::VertexFormat::Snorm8x4));
        // The null: without the bit the vertex has no tangent attribute.
        assert!(d3d::attributes(FVF, 32)
            .unwrap()
            .iter()
            .all(|a| a.location != TANGENT_LOCATION));
    }
}

#[cfg(test)]
mod gpu_tests {
    use crate::objects::{Create, CreateView};

    /// A device on one backend, with the instance flags of the renderer: no validation of the
    /// arguments of indirect draws by a compute pass (`request.rs`).
    fn device_on(backend: wgpu::Backends) -> Option<(wgpu::Device, crate::queue::Queue, String)> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = backend;
        descriptor.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        let name = format!("{:?} {}", adapter.get_info().backend, adapter.get_info().name);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map(crate::queue::Queue::pair)
            .expect("a device");
        Some((device, queue, name))
    }

    fn target(device: &wgpu::Device, format: wgpu::TextureFormat, width: u32, height: u32) -> wgpu::Texture {
        device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("tangent test target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// Submits the encoder with a copy of the target (16 bytes a texel, rows of a multiple of
    /// 256 bytes), and gives the bytes.
    fn submit_and_read(
        device: &wgpu::Device,
        queue: &crate::queue::Queue,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> Vec<u8> {
        let (width, height) = (texture.width(), texture.height());
        let row = width * 16;
        assert_eq!(row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
        let readback = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("tangent test readback"),
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.expect("the readback maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
        let bytes = readback.slice(..).get_mapped_range().expect("the readback").to_vec();
        readback.unmap();
        bytes
    }

    fn pass<'a>(encoder: &'a mut wgpu::CommandEncoder, view: &'a wgpu::TextureView) -> wgpu::RenderPass<'a> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tangent test"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    /// Each point reads its tangent as the world shader does, a vertex attribute (Snorm8x4) in
    /// the last word of the vertex, and writes it back as a word with its own number.
    const BASE_VERTEX_SHADER: &str = "
struct Out {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(flat) read: vec4u,
}
@vertex fn vs(@location(0) local: u32, @location(14) tangent: vec4f) -> Out {
    var out: Out;
    out.clip = vec4f((f32(local) + 0.5) / 8.0 - 1.0, 0.0, 0.5, 1.0);
    out.read = vec4u(pack4x8snorm(tangent), local, 0u, 1u);
    return out;
}
@fragment fn fs(in: Out) -> @location(0) vec4u {
    return in.read;
}
";

    /// Verdict 1029 C4: on Vulkan and on Direct3D 12, a vertex reads its own tangent from the
    /// vertex attribute when the base vertex is not 0: drawn directly and by one indirect call
    /// of two draws, as the renderer's runs draw. Two geometries of 8 vertices sit at the base
    /// vertices 5 and 30 of one buffer; each vertex is its number and its tangent word (bytes
    /// of at most 127, which the read and the pack give back as they are). The null: the base
    /// vertices 0 read other vertices. Needs a GPU:
    /// `cargo test -p nirender-host -- --ignored its_tangent_with_a_base_vertex --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_vertex_reads_its_tangent_with_a_base_vertex_on_both_backends() {
        const BASES: [i32; 2] = [5, 30];
        const WIDTH: u32 = 16;
        let mut vertices = vec![[0xFFFF_u32, 0]; 40];
        let word = |geometry: u32, i: u32| u32::from_le_bytes([i as u8 * 9, geometry as u8 * 50 + 3, 127, 1]);
        for (geometry, &base) in BASES.iter().enumerate() {
            for i in 0..8 {
                vertices[base as usize + i] = [(geometry * 8 + i) as u32, word(geometry as u32, i as u32)];
            }
        }
        let wanted: Vec<[u32; 4]> = (0..WIDTH).map(|x| [word(x / 8, x % 8), x, 0, 1]).collect();
        let mut backends = Vec::new();
        for backend in [wgpu::Backends::VULKAN, wgpu::Backends::DX12] {
            let (device, queue, name) = device_on(backend).unwrap_or_else(|| panic!("no adapter on {backend:?}"));
            backends.push(name.clone());
            let buffer = |label, contents: &[u8], usage| {
                device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage,
                })
            };
            let vertices = buffer("vertices", bytemuck::cast_slice(&vertices), wgpu::BufferUsages::VERTEX);
            let indexes: Vec<u16> = (0..8).collect();
            let indexes = buffer("indexes", bytemuck::cast_slice(&indexes), wgpu::BufferUsages::INDEX);
            let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("base vertex test"),
                source: wgpu::ShaderSource::Wgsl(BASE_VERTEX_SHADER.into()),
            });
            let format = wgpu::TextureFormat::Rgba32Uint;
            let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("base vertex test"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 8,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Uint32, 14 => Snorm8x4],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::PointList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
            let draw = |bases: [i32; 2], indirect: bool| -> Vec<[u32; 4]> {
                let args: Vec<u8> = bases
                    .iter()
                    .flat_map(|&base| {
                        wgpu::util::DrawIndexedIndirectArgs {
                            index_count: 8,
                            instance_count: 1,
                            first_index: 0,
                            base_vertex: base,
                            first_instance: 0,
                        }
                        .as_bytes()
                        .to_vec()
                    })
                    .collect();
                let args = buffer("indirect", &args, wgpu::BufferUsages::INDIRECT);
                let texture = target(&device, format, WIDTH, 1);
                let view = texture.counted_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                {
                    let mut pass = pass(&mut encoder, &view);
                    pass.set_pipeline(&pipeline);
                    pass.set_vertex_buffer(0, vertices.slice(..));
                    pass.set_index_buffer(indexes.slice(..), wgpu::IndexFormat::Uint16);
                    if indirect {
                        pass.multi_draw_indexed_indirect(&args, 0, 2);
                    } else {
                        for base in bases {
                            pass.draw_indexed(0..8, base, 0..1);
                        }
                    }
                }
                let bytes = submit_and_read(&device, &queue, encoder, &texture);
                bytemuck::cast_slice(&bytes).to_vec()
            };
            for indirect in [false, true] {
                assert_eq!(draw(BASES, indirect), wanted, "{name}, indirect {indirect}");
                assert_ne!(draw([0, 0], indirect), wanted, "{name}, indirect {indirect}: the null");
            }
        }
        println!("the base vertex test passed on: {}", backends.join("; "));
    }

    /// The text of the two frames of a normal map in `shader.wgsl`, between their marks.
    fn frames_text() -> &'static str {
        let shader = include_str!("shader.wgsl");
        let begin = "// NORMAL FRAMES BEGIN";
        let end = "// NORMAL FRAMES END";
        assert_eq!(shader.matches(begin).count(), 1);
        assert_eq!(shader.matches(end).count(), 1);
        &shader[shader.find(begin).unwrap()..shader.find(end).unwrap()]
    }

    /// A vertex of the frame tests: the position in the world, the coordinate, the normal, the
    /// position in the clip space and the tangent with its sign.
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct FrameVertex {
        world: [f32; 3],
        uv: [f32; 2],
        normal: [f32; 3],
        clip: [f32; 4],
        tangent: [f32; 4],
    }

    /// Each pixel turns its normal by the texel `turned` in one of the two frames of
    /// `shader.wgsl`: x 0 the tangents' frame (with y 1, the sign of the bitangent turned the
    /// other way: the null), x 1 the frame of the gradients.
    fn frame_shader() -> String {
        format!(
            "{}
struct Params {{
    turned: vec4f,
    mode: vec4u,
}}
@group(0) @binding(0) var<uniform> params: Params;
struct Out {{
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) uv: vec2f,
    @location(2) normal: vec3f,
    @location(3) tangent: vec4f,
}}
@vertex fn vs(@location(0) world: vec3f, @location(1) uv: vec2f, @location(2) normal: vec3f, @location(3) clip: vec4f, @location(4) tangent: vec4f) -> Out {{
    return Out(clip, world, uv, normal, tangent);
}}
@fragment fn fs(in: Out) -> @location(0) vec4f {{
    let normal = normalize(in.normal);
    let position_dx = dpdx(in.world);
    let position_dy = dpdy(in.world);
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    var tangent = in.tangent;
    if params.mode.y == 1u {{
        tangent.w = -tangent.w;
    }}
    var turned_normal: vec3f;
    if params.mode.x == 0u {{
        turned_normal = tangent_frame_normal(params.turned.xyz, normal, tangent);
    }} else {{
        turned_normal = gradient_frame_normal(params.turned.xyz, normal, position_dx, position_dy, uv_dx, uv_dy);
    }}
    return vec4f(turned_normal, 1.0);
}}
",
            frames_text()
        )
    }

    /// Draws the two triangles of `quad` (0 1 2, 0 2 3) at `SIDE` x `SIDE` pixels, for each mode,
    /// and gives the pixels: the turned normal, and 1 in w where the quad is.
    fn draw_frames(
        backend: wgpu::Backends,
        quad: &[FrameVertex; 4],
        turned: [f32; 3],
        modes: &[[u32; 2]],
    ) -> Vec<Vec<[f32; 4]>> {
        const SIDE: u32 = 64;
        let (device, queue, _) = device_on(backend).expect("an adapter");
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("normal frames test"),
            source: wgpu::ShaderSource::Wgsl(frame_shader().into()),
        });
        let format = wgpu::TextureFormat::Rgba32Float;
        let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("normal frames test"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<FrameVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x3, 3 => Float32x4, 4 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let corners = [quad[0], quad[1], quad[2], quad[0], quad[2], quad[3]];
        let vertices = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("normal frames test"),
            contents: bytemuck::cast_slice(&corners),
            usage: wgpu::BufferUsages::VERTEX,
        });
        modes
            .iter()
            .map(|&[x, y]| {
                let mut params = [0u8; 32];
                params[..12].copy_from_slice(bytemuck::cast_slice(&turned));
                params[16..24].copy_from_slice(bytemuck::cast_slice(&[x, y]));
                let params = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("normal frames test"),
                    contents: &params,
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("normal frames test"),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: params.as_entire_binding(),
                    }],
                });
                let texture = target(&device, format, SIDE, SIDE);
                let view = texture.counted_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                {
                    let mut pass = pass(&mut encoder, &view);
                    pass.set_pipeline(&pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.set_vertex_buffer(0, vertices.slice(..));
                    pass.draw(0..6, 0..1);
                }
                bytemuck::cast_slice(&submit_and_read(&device, &queue, encoder, &texture)).to_vec()
            })
            .collect()
    }

    /// A texel of a spec map comes out in the one layout of the shader for each layout
    /// (`pbr_layout` of `shader.wgsl`, as it is). Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_spec_map_of_each_layout_reads_as_roughness_and_occlusion() {
        let shader = include_str!("shader.wgsl");
        let (begin, end) = ("// PBR LAYOUT BEGIN", "// PBR LAYOUT END");
        let layout = &shader[shader.find(begin).unwrap()..shader.find(end).unwrap()];
        let text = format!(
            "{}{layout}
@group(0) @binding(0) var<storage, read_write> out: array<vec4f, 2>;
@compute @workgroup_size(1) fn cs() {{
    for (var i = 0u; i < 2u; i++) {{
        out[i] = pbr_layout(vec4f(0.125, 0.25, 0.5, 0.75), 7u | (i * 8u));
    }}
}}
",
            crate::draw_bits::wgsl()
        );
        let (device, queue, _) = device_on(wgpu::Backends::all()).expect("an adapter");
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spec layout test"),
            source: wgpu::ShaderSource::Wgsl(text.into()),
        });
        let pipeline = device.counted_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("spec layout test"),
            layout: None,
            module: &module,
            entry_point: Some("cs"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = |usage| {
            device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("spec layout test"),
                size: 32,
                usage,
                mapped_at_creation: false,
            })
        };
        let out = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spec layout test"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: out.as_entire_binding(),
            }],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, &read, 0, 32);
        queue.submit([encoder.finish()]);
        read.slice(..)
            .map_async(wgpu::MapMode::Read, |mapped| mapped.expect("the map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the poll");
        let bytes = read.slice(..).get_mapped_range().expect("the range").to_vec();
        let texels: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
        // As it is; then the root of the alpha 0.9 - 0.875 * 0.25, with the blue left out.
        let wanted = [[0.25, 0.5], [0.825_379, 1.0]];
        for (texel, [green, blue]) in texels.iter().zip(wanted) {
            assert!((texel[1] - green).abs() < 1e-3, "{texel:?}");
            assert_eq!([texel[0], texel[2], texel[3]], [0.125, blue, 0.75]);
        }
    }

    /// The tangent of the first corner as the pass makes it and the shader reads it: the packed
    /// word, unpacked as `unpack4x8snorm` does.
    fn helper_tangent(backend: wgpu::Backends, quad: &[FrameVertex; 4]) -> [f32; 4] {
        let vertices = quad.each_ref().map(|v| {
            let values = v.world.iter().chain(&v.normal).chain(&v.uv);
            values.flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>()
        });
        let words = crate::renderer::tangent_pool_tests::quad_tangents(backend, &vertices);
        assert!(words.iter().all(|&word| word != 0));
        words[0].to_le_bytes().map(|byte| (f32::from(byte as i8) / 127.0).max(-1.0))
    }

    /// One level of a channel of an 8-bit normal map: 2 / 255 of the range [-1, 1].
    const LEVEL: f32 = 2.0 / 255.0;

    /// The largest difference of a channel between two pictures, over the pixels of the quad
    /// at least 2 pixels from an edge of the picture.
    fn largest_difference(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
        const SIDE: usize = 64;
        let mut largest = 0f32;
        for y in 2..SIDE - 2 {
            for x in 2..SIDE - 2 {
                let (p, q) = (a[y * SIDE + x], b[y * SIDE + x]);
                assert!(p[3] == 1.0 && q[3] == 1.0, "the quad covers the picture");
                largest = (0..3).map(|c| (p[c] - q[c]).abs()).fold(largest, f32::max);
            }
        }
        largest
    }

    /// T3 of the plan (verdict 1022 C2): a flat quad facing the camera fills the picture, with a
    /// texel that leans in both u and v, and coordinates turned against the axes of the screen
    /// (u along (0.8, 0.6), v along (-0.6, 0.8)); once as they are and once with u mirrored. The
    /// tangent is the helper's, packed as the vertices hold it. The frame of the tangents and the
    /// frame of the gradients agree within 1 level in each channel. The null: the bitangent of
    /// the other sign differs by more. A wrong green convention or sign of the helper fails.
    /// Needs a GPU: `cargo test -p nirender-host -- --ignored frames_agree --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_tangent_and_gradient_frames_agree_on_a_flat_quad() {
        let turned = {
            let t = [0.3f32, 0.4, 0.866];
            let length = t.iter().map(|c| c * c).sum::<f32>().sqrt();
            t.map(|c| c / length)
        };
        // The space of the quad is left-handed for the eye (its normal is -z), or right-handed (+z), as
        // the world of the game is.
        for (mirrored, toward_eye) in [(false, -1.0), (true, -1.0), (false, 1.0), (true, 1.0)] {
            let corner = |x: f32, y: f32| {
                let u = 0.8 * x + 0.6 * y;
                FrameVertex {
                    world: [x, y, 0.0],
                    uv: [if mirrored { -u } else { u }, -0.6 * x + 0.8 * y],
                    normal: [0.0, 0.0, toward_eye],
                    clip: [x, y, 0.5, 1.0],
                    tangent: [0.0; 4],
                }
            };
            let mut quad = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
            for backend in [wgpu::Backends::VULKAN, wgpu::Backends::DX12] {
                let tangent = helper_tangent(backend, &quad);
                for vertex in &mut quad {
                    vertex.tangent = tangent;
                }
                let pictures = draw_frames(backend, &quad, turned, &[[0, 0], [1, 0], [0, 1]]);
                let agree = largest_difference(&pictures[0], &pictures[1]);
                let null = largest_difference(&pictures[2], &pictures[1]);
                println!(
                    "{backend:?}, mirrored u {mirrored}, normal z {toward_eye}: tangent {tangent:?}; frames differ by {:.3} levels at most; the null by {:.1}",
                    agree / LEVEL,
                    null / LEVEL
                );
                assert!(
                    agree <= LEVEL,
                    "{backend:?}, mirrored u {mirrored}, normal z {toward_eye}: {} levels",
                    agree / LEVEL
                );
                assert!(
                    null > LEVEL,
                    "{backend:?}, mirrored u {mirrored}, normal z {toward_eye}: the null does not show"
                );
            }
        }
    }

    /// The normals and the light directions of the vertex stage have length 1. A vector with no
    /// length gives zero, not a NaN, and so does one whose square is too small for a number of 32
    /// bits. A spot light with no direction gives no light. Needs a GPU:
    /// `cargo test -- --ignored a_vector_with_no_length` in `host`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_vector_with_no_length_gives_no_light_and_no_nan() {
        let shader = include_str!("shader.wgsl");
        let function = &shader[shader.find("fn unit_or_zero(").expect("the function")..];
        let function = &function[..function.find("\n}\n").expect("its end") + 3];
        let source = format!(
            "struct Light {{ position: vec4f, direction: vec4f, attenuation: vec4f, cone: vec4f }}
             {}
             {function}
             @group(0) @binding(0) var<storage, read_write> vectors: array<vec4f>;
             @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3u) {{
                 let given = vectors[id.x];
                 let light = Light(vec4f(0.0, 0.0, 0.0, 2.0), given, vec4f(1.0), vec4f(0.9, 0.8, 0.0, 0.0));
                 vectors[id.x] = vec4f(unit_or_zero(given.xyz), spot_cone(light, vec3f(0.0, 0.0, 1.0)));
             }}",
            crate::spot::WGSL
        );
        let given: [[f32; 4]; 4] = [
            [0.0; 4],
            [1.0e-30, 0.0, 0.0, 0.0],
            [0.0, 0.0, -2.0, 0.0],
            [3.0, 4.0, 0.0, 0.0],
        ];
        let expected: [[f32; 4]; 4] = [[0.0; 4], [0.0; 4], [0.0, 0.0, -1.0, 1.0], [0.6, 0.8, 0.0, 0.0]];

        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("unit or zero test"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.counted_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("unit or zero test"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let normals = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("unit or zero test"),
            contents: bytemuck::cast_slice(&given),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let readback = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("unit or zero readback"),
            size: normals.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: normals.as_entire_binding(),
            }],
        });

        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(given.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&normals, 0, &readback, 0, normals.size());
        queue.submit([encoder.finish()]);
        readback.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();

        let mapped = readback.slice(..).get_mapped_range().expect("the normals");
        let made: &[[f32; 4]] = bytemuck::cast_slice(&mapped);
        for ((given, made), expected) in given.iter().zip(made).zip(&expected) {
            let near = made
                .iter()
                .zip(expected)
                .all(|(made, expected)| (made - expected).abs() < 1.0e-6);
            assert!(near, "{given:?} gives {made:?}, not {expected:?}");
        }
    }
}
