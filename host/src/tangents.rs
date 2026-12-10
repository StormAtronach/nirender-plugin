//! The tangents of the vertices of a shape, for the frame of its normal map (W767).
//!
//! The PBR shader turns the value of a normal map into the surface's frame: the tangent (the
//! way in which the coordinate u of stage 0 grows), the bitangent (the way in which v grows) and
//! the normal. Without tangents it takes that frame from the screen derivatives, which are the
//! same for each block of 2 x 2 pixels, so a fine normal map shows square blocks in its
//! highlights. With the tangents of this module the frame is smooth across each triangle.
//!
//! - The tangents come from the positions, the normals and coordinate set 0 of the vertices, and
//!   from the triangles of the index list or of the strips, once, when the geometry record
//!   arrives (`Renderer::geometry`), while the switch `MGE_XE_PBR` is on.
//! - Two methods: the Mikkelsen tangent space (`bevy_mikktspace`, the default), and a sum of
//!   the tangents of each vertex's triangles (`MGE_XE_TANGENT_SUM=1`, a test switch for the
//!   comparison of verdict 1022). One of them goes before the merge.
//! - A tangent is packed as Snorm8x4 in a u32: x, y, z of the direction, and in w the sign of
//!   the bitangent (+1 when the bitangent is cross(normal, tangent), -1 when it is the other
//!   way: the coordinates are mirrored). A vertex with no tangent gets 0: the shader then keeps
//!   the derivative frame.

use crate::d3d;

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
        (layout.coordinate + 8 <= layout.stride && layout.normal + 12 <= layout.stride).then_some(layout)
    }
}

/// The method of the tangents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Method {
    /// The Mikkelsen tangent space (`bevy_mikktspace`).
    Mikkelsen,
    /// The sum of the tangents of each vertex's triangles, made at a right angle to its normal.
    Sum,
}

/// The tangents of one geometry, and its counts for the report.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Tangents {
    /// One packed tangent for each vertex ([`pack`]).
    pub(crate) packed: Vec<u32>,
    /// The vertices with no tangent (0).
    pub(crate) none: u32,
    /// [`Method::Mikkelsen`]: the vertices whose corners got tangents more than 1 degree apart,
    /// or bitangents of the other sign (a seam of the coordinates). The first corner is kept.
    pub(crate) split: u32,
}

/// The triangles of an index list (`strips` empty) or of strips, as indexes of the geometry's
/// vertices. A triangle that names a vertex twice, or a vertex past `vertices`, is left out. The
/// odd triangles of a strip are turned back, so that all triangles have the winding of the first.
pub(crate) fn triangles(indexes: &[u8], entries: u32, strips: &[u16], vertices: u32) -> Vec<[u32; 3]> {
    let index = |i: usize| u32::from(u16::from_le_bytes([indexes[i * 2], indexes[i * 2 + 1]]));
    let entries = (entries as usize).min(indexes.len() / 2);
    let mut list = Vec::new();
    let mut keep = |triangle: [u32; 3]| {
        let [a, b, c] = triangle;
        if a != b && b != c && a != c && a < vertices && b < vertices && c < vertices {
            list.push(triangle);
        }
    };
    if strips.is_empty() {
        for first in (0..entries / 3 * 3).step_by(3) {
            keep([index(first), index(first + 1), index(first + 2)]);
        }
    } else {
        let mut start = 0usize;
        for &length in strips {
            let end = (start + length as usize).min(entries);
            for first in start..end.saturating_sub(2) {
                let (a, b, c) = (index(first), index(first + 1), index(first + 2));
                keep(if (first - start) % 2 == 0 { [a, b, c] } else { [b, a, c] });
            }
            start += length as usize;
        }
    }
    list
}

/// Packs a tangent and the sign of its bitangent as Snorm8x4: x in the low byte. WGSL's
/// `unpack4x8snorm` reads it.
pub(crate) fn pack(tangent: [f32; 3], sign: f32) -> u32 {
    let byte = |value: f32| (value.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8;
    u32::from_le_bytes([byte(tangent[0]), byte(tangent[1]), byte(tangent[2]), byte(sign)])
}

/// The tangents of the vertices `vertex_bytes` (laid out as `layout` says) over `triangles`.
pub(crate) fn tangents(method: Method, layout: Layout, vertex_bytes: &[u8], triangles: &[[u32; 3]]) -> Tangents {
    let mesh = Mesh::new(layout, vertex_bytes);
    match method {
        Method::Sum => mesh.sum(triangles),
        Method::Mikkelsen => mesh.mikkelsen(triangles),
    }
}

type Vec3 = [f32; 3];

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The part of `tangent` at a right angle to the unit `normal`, of length 1, or [`None`] when
/// that part is too short to have a direction.
fn across(tangent: Vec3, normal: Vec3) -> Option<Vec3> {
    let flat = sub(tangent, scale(normal, dot(normal, tangent)));
    let length = dot(flat, flat).sqrt();
    (length > 1e-6).then(|| scale(flat, 1.0 / length))
}

/// The packed tangent of a vertex from its tangent direction and its bitangent direction: the
/// sign is the side of cross(normal, tangent) on which the bitangent is.
fn packed(normal: Vec3, tangent: Vec3, bitangent: Vec3) -> Option<u32> {
    let tangent = across(tangent, normal)?;
    let sign = if dot(cross(normal, tangent), bitangent) < 0.0 {
        -1.0
    } else {
        1.0
    };
    Some(pack(tangent, sign))
}

/// The values of the vertices that the methods read.
struct Mesh {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    coordinates: Vec<[f32; 2]>,
}

impl Mesh {
    fn new(layout: Layout, vertex_bytes: &[u8]) -> Mesh {
        let float = |at: usize| {
            f32::from_le_bytes([
                vertex_bytes[at],
                vertex_bytes[at + 1],
                vertex_bytes[at + 2],
                vertex_bytes[at + 3],
            ])
        };
        let count = vertex_bytes.len() / layout.stride;
        let three = |vertex: usize, offset: usize| {
            let at = vertex * layout.stride + offset;
            [float(at), float(at + 4), float(at + 8)]
        };
        let normal = |vertex: usize| {
            let n = three(vertex, layout.normal);
            let length = dot(n, n).sqrt();
            if length > 1e-6 {
                scale(n, 1.0 / length)
            } else {
                [0.0, 0.0, 0.0]
            }
        };
        Mesh {
            positions: (0..count).map(|v| three(v, 0)).collect(),
            normals: (0..count).map(normal).collect(),
            coordinates: (0..count)
                .map(|v| {
                    let at = v * layout.stride + layout.coordinate;
                    [float(at), float(at + 4)]
                })
                .collect(),
        }
    }

    fn finish(&self, tangent_of: impl Fn(usize) -> Option<u32>) -> Tangents {
        let packed: Vec<u32> = (0..self.positions.len()).map(|v| tangent_of(v).unwrap_or(0)).collect();
        Tangents {
            none: packed.iter().filter(|&&t| t == 0).count() as u32,
            packed,
            split: 0,
        }
    }

    /// For each triangle, the ways in which u and v grow (from its edges and the edges of its
    /// coordinates), added into each of its vertices; then each vertex's sum, at a right angle
    /// to its normal.
    fn sum(&self, triangles: &[[u32; 3]]) -> Tangents {
        let mut u_ways = vec![[0.0f32; 3]; self.positions.len()];
        let mut v_ways = vec![[0.0f32; 3]; self.positions.len()];
        for &[a, b, c] in triangles {
            let (a, b, c) = (a as usize, b as usize, c as usize);
            let (edge_1, edge_2) = (
                sub(self.positions[b], self.positions[a]),
                sub(self.positions[c], self.positions[a]),
            );
            let (st, s1, s2) = (self.coordinates[a], self.coordinates[b], self.coordinates[c]);
            let (du_1, dv_1, du_2, dv_2) = (s1[0] - st[0], s1[1] - st[1], s2[0] - st[0], s2[1] - st[1]);
            let area = du_1 * dv_2 - du_2 * dv_1;
            if area.abs() <= 1e-12 {
                continue;
            }
            let u_way = scale(sub(scale(edge_1, dv_2), scale(edge_2, dv_1)), 1.0 / area);
            let v_way = scale(sub(scale(edge_2, du_1), scale(edge_1, du_2)), 1.0 / area);
            for vertex in [a, b, c] {
                u_ways[vertex] = add(u_ways[vertex], u_way);
                v_ways[vertex] = add(v_ways[vertex], v_way);
            }
        }
        self.finish(|v| packed(self.normals[v], u_ways[v], v_ways[v]))
    }

    /// The Mikkelsen tangent space of the triangles. The crate gives a tangent for each corner
    /// of a triangle; a vertex keeps the one of its first corner.
    fn mikkelsen(&self, triangles: &[[u32; 3]]) -> Tangents {
        let mut faces = Faces {
            mesh: self,
            triangles,
            corners: vec![None; self.positions.len()],
            split: 0,
        };
        // The crate's error type has no value: the call cannot fail.
        let _ = bevy_mikktspace::generate_tangents(&mut faces);
        let (corners, split) = (faces.corners, faces.split);
        let mut tangents =
            self.finish(|v| corners[v].and_then(|(tangent, bitangent)| packed(self.normals[v], tangent, bitangent)));
        tangents.split = split;
        tangents
    }
}

/// The triangles of a [`Mesh`] as the crate reads them, and the tangents it writes back.
struct Faces<'a> {
    mesh: &'a Mesh,
    triangles: &'a [[u32; 3]],
    /// For each vertex: the tangent and bitangent of its first corner.
    corners: Vec<Option<(Vec3, Vec3)>>,
    split: u32,
}

impl bevy_mikktspace::Geometry for Faces<'_> {
    fn num_faces(&self) -> usize {
        self.triangles.len()
    }

    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }

    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mesh.positions[self.triangles[face][vert] as usize]
    }

    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mesh.normals[self.triangles[face][vert] as usize]
    }

    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.mesh.coordinates[self.triangles[face][vert] as usize]
    }

    fn set_tangent(&mut self, tangent_space: Option<bevy_mikktspace::TangentSpace>, face: usize, vert: usize) {
        let Some(space) = tangent_space else {
            return;
        };
        let vertex = self.triangles[face][vert] as usize;
        let corner = (space.tangent(), space.bi_tangent());
        match self.corners[vertex] {
            None => self.corners[vertex] = Some(corner),
            Some((tangent, bitangent)) => {
                // cos(1 degree) = 0.99985.
                let apart = dot(tangent, corner.0) < 0.99985;
                let flipped = dot(bitangent, corner.1) < 0.0;
                self.split += u32::from(apart || flipped);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The FVF of a vertex with a position, a normal and one coordinate set: 32 bytes.
    const FVF: u32 = 0x2 | 0x10 | 0x100;

    fn vertex(position: Vec3, normal: Vec3, coordinate: [f32; 2]) -> Vec<u8> {
        position
            .iter()
            .chain(normal.iter())
            .chain(coordinate.iter())
            .flat_map(|f| f.to_le_bytes())
            .collect()
    }

    fn indexes(list: &[u16]) -> Vec<u8> {
        list.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// A unit quad in the plane z = 0, normal +z, u along +x; v along +y, or along -y with
    /// `mirrored`.
    fn quad(mirrored: bool) -> Vec<u8> {
        let v = |y: f32| if mirrored { 1.0 - y } else { y };
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
            .iter()
            .flat_map(|&[x, y]| vertex([x, y, 0.0], [0.0, 0.0, 1.0], [x, v(y)]))
            .collect()
    }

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
    fn a_quad_whose_u_grows_along_x_has_the_tangent_x() {
        let list = indexes(&[0, 1, 2, 0, 2, 3]);
        let triangles = triangles(&list, 6, &[], 4);
        assert_eq!(triangles.len(), 2);
        for method in [Method::Sum, Method::Mikkelsen] {
            let made = tangents(method, layout(), &quad(false), &triangles);
            assert_eq!(made.packed, vec![pack([1.0, 0.0, 0.0], 1.0); 4], "{method:?}");
            assert_eq!((made.none, made.split), (0, 0), "{method:?}");
        }
    }

    #[test]
    fn mirrored_coordinates_give_the_sign_minus_1() {
        let list = indexes(&[0, 1, 2, 0, 2, 3]);
        let triangles = triangles(&list, 6, &[], 4);
        for method in [Method::Sum, Method::Mikkelsen] {
            let made = tangents(method, layout(), &quad(true), &triangles);
            assert_eq!(made.packed, vec![pack([1.0, 0.0, 0.0], -1.0); 4], "{method:?}");
        }
        // The null: the sign differs from the quad that is not mirrored.
        assert_ne!(pack([1.0, 0.0, 0.0], -1.0), pack([1.0, 0.0, 0.0], 1.0));
    }

    #[test]
    fn a_strip_gives_the_triangles_of_the_list() {
        // The strip 1 0 2 3 is the list (1 0 2) (0 2 3) after the second is turned back: (2 0 3).
        let strip = triangles(&indexes(&[1, 0, 2, 3]), 4, &[4], 4);
        assert_eq!(strip, vec![[1, 0, 2], [2, 0, 3]]);
        for method in [Method::Sum, Method::Mikkelsen] {
            let from_strip = tangents(method, layout(), &quad(false), &strip);
            let list = triangles(&indexes(&[0, 1, 2, 0, 2, 3]), 6, &[], 4);
            assert_eq!(
                from_strip.packed,
                tangents(method, layout(), &quad(false), &list).packed,
                "{method:?}"
            );
        }
    }

    #[test]
    fn a_triangle_that_names_a_vertex_twice_is_left_out() {
        let strip = triangles(&indexes(&[0, 1, 2, 2, 3, 3, 0]), 7, &[7], 4);
        assert!(strip.iter().all(|[a, b, c]| a != b && b != c && a != c), "{strip:?}");
        let past = triangles(&indexes(&[0, 1, 9]), 3, &[], 4);
        assert!(past.is_empty(), "a vertex past the geometry");
    }

    #[test]
    fn a_vertex_of_no_triangle_has_no_tangent() {
        let mut bytes = quad(false);
        bytes.extend(vertex([5.0, 5.0, 0.0], [0.0, 0.0, 1.0], [0.5, 0.5]));
        let triangles = triangles(&indexes(&[0, 1, 2, 0, 2, 3]), 6, &[], 5);
        for method in [Method::Sum, Method::Mikkelsen] {
            let made = tangents(method, layout(), &bytes, &triangles);
            assert_eq!((made.packed[4], made.none), (0, 1), "{method:?}");
        }
    }

    #[test]
    fn coordinates_of_no_area_give_no_tangent_by_the_sum() {
        let flat: Vec<u8> = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]
            .iter()
            .flat_map(|&[x, y]| vertex([x, y, 0.0], [0.0, 0.0, 1.0], [0.25, 0.25]))
            .collect();
        let made = tangents(Method::Sum, layout(), &flat, &[[0, 1, 2]]);
        assert_eq!((made.packed, made.none), (vec![0; 3], 3));
    }

    #[test]
    fn the_tangent_is_made_at_a_right_angle_to_the_normal() {
        // The quad's normals lean towards +x: the tangent leaves its part along the normal.
        let n = [0.6, 0.0, 0.8];
        let bytes: Vec<u8> = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
            .iter()
            .flat_map(|&[x, y]| vertex([x, y, 0.0], n, [x, y]))
            .collect();
        let triangles = triangles(&indexes(&[0, 1, 2, 0, 2, 3]), 6, &[], 4);
        let made = tangents(Method::Sum, layout(), &bytes, &triangles);
        assert_eq!(made.packed[0], pack([0.8, 0.0, -0.6], 1.0));
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;
    use crate::objects::{Create, CreateView};

    /// A device on one backend, with the instance flags of the renderer: no validation of the
    /// arguments of indirect draws by a compute pass (`request.rs`).
    fn device_on(backend: wgpu::Backends) -> Option<(wgpu::Device, wgpu::Queue, String)> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = backend;
        descriptor.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        let name = format!("{:?} {}", adapter.get_info().backend, adapter.get_info().name);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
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
        queue: &wgpu::Queue,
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

    /// Each point reads the word of `tangents` at its `vertex_index` and the delta, as the world
    /// shader does, and writes it with its own number (from its vertex) and its index.
    const BASE_VERTEX_SHADER: &str = "
struct Out {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(flat) read: vec4u,
}
@group(0) @binding(0) var<storage, read> tangents: array<u32>;
@group(0) @binding(1) var<uniform> delta: vec4i;
@vertex fn vs(@location(0) local: u32, @builtin(vertex_index) index: u32) -> Out {
    var out: Out;
    out.clip = vec4f((f32(local) + 0.5) / 8.0 - 1.0, 0.0, 0.5, 1.0);
    out.read = vec4u(tangents[u32(i32(index) + delta.x)], local, index, 1u);
    return out;
}
@fragment fn fs(in: Out) -> @location(0) vec4u {
    return in.read;
}
";

    /// Verdict 1026 C2: on Vulkan and on Direct3D 12, a vertex finds its tangent at its
    /// `vertex_index` and its draw's delta when the base vertex is not 0: drawn directly and by
    /// one indirect call of two draws, as the renderer's runs draw. Two geometries of 8 vertices
    /// sit at the base vertices 5 and 30, their tangents at the words 20 and 45: the delta is 15
    /// for both. The null: the delta without the base vertex (the first tangent, 20) reads other
    /// words. If a backend fails, the addendum comes back. Needs a GPU:
    /// `cargo test -p nirender-host -- --ignored tangent_at_its_vertex_index --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_vertex_reads_its_tangent_at_its_vertex_index_on_both_backends() {
        const BASES: [i32; 2] = [5, 30];
        const FIRSTS: [usize; 2] = [20, 45];
        const WIDTH: u32 = 16;
        let mut locals = vec![0xFFFF_u32; 40];
        let mut words = vec![7u32; 64];
        for (geometry, (&base, &first)) in BASES.iter().zip(&FIRSTS).enumerate() {
            for i in 0..8 {
                locals[base as usize + i] = (geometry * 8 + i) as u32;
                words[first + i] = 1000 * (geometry as u32 + 1) + i as u32;
            }
        }
        let wanted: Vec<[u32; 4]> = (0..WIDTH)
            .map(|x| {
                let (geometry, i) = ((x / 8) as usize, x % 8);
                [words[FIRSTS[geometry] + i as usize], x, BASES[geometry] as u32 + i, 1]
            })
            .collect();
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
            let vertices = buffer("locals", bytemuck::cast_slice(&locals), wgpu::BufferUsages::VERTEX);
            let indexes: Vec<u16> = (0..8).collect();
            let indexes = buffer("indexes", bytemuck::cast_slice(&indexes), wgpu::BufferUsages::INDEX);
            let tangents = buffer("tangents", bytemuck::cast_slice(&words), wgpu::BufferUsages::STORAGE);
            let args: Vec<u8> = BASES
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
                        array_stride: 4,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Uint32],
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
            let draw = |delta: i32, indirect: bool| -> Vec<[u32; 4]> {
                let delta = buffer("delta", bytemuck::cast_slice(&[delta, 0, 0, 0]), wgpu::BufferUsages::UNIFORM);
                let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("base vertex test"),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: tangents.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: delta.as_entire_binding(),
                        },
                    ],
                });
                let texture = target(&device, format, WIDTH, 1);
                let view = texture.counted_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                {
                    let mut pass = pass(&mut encoder, &view);
                    pass.set_pipeline(&pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.set_vertex_buffer(0, vertices.slice(..));
                    pass.set_index_buffer(indexes.slice(..), wgpu::IndexFormat::Uint16);
                    if indirect {
                        pass.multi_draw_indexed_indirect(&args, 0, 2);
                    } else {
                        for base in BASES {
                            pass.draw_indexed(0..8, base, 0..1);
                        }
                    }
                }
                let bytes = submit_and_read(&device, &queue, encoder, &texture);
                bytemuck::cast_slice(&bytes).to_vec()
            };
            for indirect in [false, true] {
                assert_eq!(draw(15, indirect), wanted, "{name}, indirect {indirect}");
                assert_ne!(draw(20, indirect), wanted, "{name}, indirect {indirect}: the null");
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
    fn draw_frames(quad: &[FrameVertex; 4], turned: [f32; 3], modes: &[[u32; 2]]) -> Vec<Vec<[f32; 4]>> {
        const SIDE: u32 = 64;
        let (device, queue, _) = device_on(wgpu::Backends::all()).expect("an adapter");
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

    /// The tangent of the first corner as the helper makes it (Mikkelsen) and the shader reads
    /// it: the packed word, unpacked as `unpack4x8snorm` does.
    fn helper_tangent(quad: &[FrameVertex; 4]) -> [f32; 4] {
        let bytes: Vec<u8> = quad
            .iter()
            .flat_map(|v| v.world.iter().chain(&v.normal).chain(&v.uv).flat_map(|f| f.to_le_bytes()))
            .collect();
        let layout = Layout::of(0x2 | 0x10 | 0x100, 32).expect("the layout");
        let made = tangents(Method::Mikkelsen, layout, &bytes, &[[0, 1, 2], [0, 2, 3]]);
        assert_eq!(made.none, 0);
        made.packed[0]
            .to_le_bytes()
            .map(|byte| (f32::from(byte as i8) / 127.0).max(-1.0))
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
        for mirrored in [false, true] {
            // The quad faces the camera: its normal is -z, the way to the eye in the clip space.
            let corner = |x: f32, y: f32| {
                let u = 0.8 * x + 0.6 * y;
                FrameVertex {
                    world: [x, y, 0.0],
                    uv: [if mirrored { -u } else { u }, -0.6 * x + 0.8 * y],
                    normal: [0.0, 0.0, -1.0],
                    clip: [x, y, 0.5, 1.0],
                    tangent: [0.0; 4],
                }
            };
            let mut quad = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
            let tangent = helper_tangent(&quad);
            for vertex in &mut quad {
                vertex.tangent = tangent;
            }
            let pictures = draw_frames(&quad, turned, &[[0, 0], [1, 0], [0, 1]]);
            let agree = largest_difference(&pictures[0], &pictures[1]);
            let null = largest_difference(&pictures[2], &pictures[1]);
            println!(
                "mirrored u {mirrored}: tangent {tangent:?}; frames differ by {:.3} levels at most; the null by {:.1}",
                agree / LEVEL,
                null / LEVEL
            );
            assert!(agree <= LEVEL, "mirrored u {mirrored}: {} levels", agree / LEVEL);
            assert!(null > LEVEL, "mirrored u {mirrored}: the null does not show");
        }
    }

    /// The mean change of the turned normal from a pixel to the next, in levels, over the pairs
    /// that cross the border of a 2 x 2 block and over the pairs inside a block, in both axes.
    fn block_steps(picture: &[[f32; 4]]) -> (f64, f64) {
        const SIDE: usize = 64;
        let (mut border, mut inside) = ((0f64, 0u32), (0f64, 0u32));
        let mut add = |a: [f32; 4], b: [f32; 4], first: usize| {
            if a[3] != 1.0 || b[3] != 1.0 {
                return;
            }
            let step = (0..3).map(|c| f64::from((a[c] - b[c]).abs())).fold(0.0, f64::max) / f64::from(LEVEL);
            let sum = if first % 2 == 1 { &mut border } else { &mut inside };
            sum.0 += step;
            sum.1 += 1;
        };
        for y in 1..SIDE - 2 {
            for x in 1..SIDE - 2 {
                add(picture[y * SIDE + x], picture[y * SIDE + x + 1], x);
                add(picture[y * SIDE + x], picture[(y + 1) * SIDE + x], y);
            }
        }
        (border.0 / f64::from(border.1.max(1)), inside.0 / f64::from(inside.1.max(1)))
    }

    /// T4 of the plan: a quad seen at an angle (its far side 6 times as far), whose normals bend
    /// across it, with a texel that leans in u. The frame of the gradients is one value for each
    /// 2 x 2 block of pixels, so its turned normal steps at the borders of the blocks more than
    /// inside them: the null, at least 0.1 level more. The frame of the tangents follows each
    /// pixel: its step at a border is within 0.02 level of its step inside. One texel for the
    /// whole quad (the plan named a map of noise): noise adds the same to both kinds of pairs.
    /// Needs a GPU: `cargo test -p nirender-host -- --ignored no_step_at_the_blocks --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_tangent_frame_has_no_step_at_the_blocks() {
        let corner = |x: f32, y: f32| {
            let far = 1.0 + 2.5 * (y + 1.0);
            let normal = [0.7 * x, 0.0, -1.0];
            FrameVertex {
                world: [x, y, 0.0],
                uv: [4.0 * x, 4.0 * y],
                normal,
                clip: [x * far, y * far, 0.5 * far, far],
                tangent: [0.0; 4],
            }
        };
        let mut quad = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
        let bytes: Vec<u8> = quad
            .iter()
            .flat_map(|v| v.world.iter().chain(&v.normal).chain(&v.uv).flat_map(|f| f.to_le_bytes()))
            .collect();
        let layout = Layout::of(0x2 | 0x10 | 0x100, 32).expect("the layout");
        let made = tangents(Method::Mikkelsen, layout, &bytes, &[[0, 1, 2], [0, 2, 3]]);
        for (vertex, word) in quad.iter_mut().zip(&made.packed) {
            vertex.tangent = word.to_le_bytes().map(|byte| (f32::from(byte as i8) / 127.0).max(-1.0));
        }
        let pictures = draw_frames(&quad, [0.6, 0.0, 0.8], &[[0, 0], [1, 0]]);
        let (tangent_border, tangent_inside) = block_steps(&pictures[0]);
        let (gradient_border, gradient_inside) = block_steps(&pictures[1]);
        println!(
            "steps in levels, at the borders of the blocks and inside them: tangents {tangent_border:.3} and {tangent_inside:.3}, gradients {gradient_border:.3} and {gradient_inside:.3}"
        );
        assert!(gradient_border - gradient_inside >= 0.1, "the null does not show");
        assert!((tangent_border - tangent_inside).abs() <= 0.02);
    }
}
