//! The land grid of W811 (design w811-near-ground-v2, section 10.3): the texture of each
//! 512-unit square of the 3 x 3 loaded cells, from the plugin's [`tag::LAND_GRID`] record, as
//! slots of the frame's texture arrays in a storage buffer for the land variants of the world
//! shader (`land_texel` in `shader.wgsl`, [`crate::LAND_BIT`]).
//!
//! The record is the one home of the grid's origin and of its textures. "None", or no record
//! yet, means no grid: the land draws as before the grid. The plugin sends a record only when the
//! grid changed, so the helper keeps the last one.
//!
//! The buffer ([`grid_buffer`], binding 15 of the frame group): a header of 16 bytes (the origin
//! in squares as 2 i32, 1 when the blend is in linear light, 0), then [`tag::LAND_GRID_SQUARES`]
//! slots, row by row from the origin (index `(y - origin y) * 48 + (x - origin x)`). A slot of 0
//! is "no land": the shader takes the own square's texture there. Slot 0 of the arrays is white,
//! so no land texture has it. A square whose handle got slot 0 (an unknown handle, or a full
//! array: [`Renderer::frame_texture_slot`]) is written as no land, never as white, and counted.
//!
//! The slots are taken at the start of the frame, before the first draw: each new slot makes the
//! frame's texture groups again ([`Renderer::forget_array_groups`]). A record that changes the
//! grid in the frame takes its slots at once (it comes at the start of the world scene).

use crate::objects::Create;
use crate::retained::RetainedCounts;
use crate::{tag, word, LandBlendMode, Renderer};

/// The bytes of the buffer's header: the origin, the linear flag and one unused word.
const GRID_HEADER_BYTES: usize = 16;
/// The bytes of the buffer: the header, then the slots.
const BUFFER_BYTES: usize = GRID_HEADER_BYTES + tag::LAND_GRID_SQUARES * 4;

/// The buffer of the land grid, with every square "no land" (wgpu gives a new buffer zeros).
pub(crate) fn grid_buffer(device: &wgpu::Device) -> wgpu::Buffer {
    device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some("land grid"),
        size: BUFFER_BYTES as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The bytes of the buffer: the header (the `origin` in squares, 1 when the blend is `linear`,
/// 0), then the frame slot of each square, row by row from the origin.
fn buffer_bytes(origin: [i32; 2], linear: bool, slots: impl Iterator<Item = u32>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(BUFFER_BYTES);
    bytes.extend_from_slice(&origin[0].to_le_bytes());
    bytes.extend_from_slice(&origin[1].to_le_bytes());
    bytes.extend_from_slice(&u32::from(linear).to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    for slot in slots {
        bytes.extend_from_slice(&slot.to_le_bytes());
    }
    bytes
}

/// The grid, its slots and its counts.
pub(crate) struct LandGrid {
    /// The origin and the texture handles of the last record; `None` for "none" or no record.
    grid: Option<([i32; 2], Box<[u32; tag::LAND_GRID_SQUARES]>)>,
    /// The bytes of the buffer as last written; empty when nothing was written.
    written: Vec<u8>,
    /// The frame took the grid's slots: the main view draws the land variants
    /// ([`LandGrid::active`]).
    taken: bool,
    pub(crate) counts: Counts,
    /// The counts at the last mark ([`LandGrid::mark_line`]).
    mark: Counts,
    /// The table's land counts at the last mark: the variants drawn, the pass slots left out and
    /// the land instances of another form.
    mark_table: [u64; 3],
}

/// The counts of the grid.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Counts {
    /// The records of a grid and of "none".
    pub(crate) grids: u64,
    pub(crate) nones: u64,
    /// The frames that took slots for a grid, and the time of it.
    pub(crate) frames: u64,
    pub(crate) slot_ticks: u64,
    /// The most ticks of one frame's slots.
    pub(crate) slot_ticks_most: u64,
    /// The writes of the buffer.
    pub(crate) writes: u64,
    /// The squares with a handle that got slot 0, in all frames, and in the last frame.
    pub(crate) no_slot: u64,
    pub(crate) no_slot_last: u32,
    /// The squares with no land in the last grid.
    pub(crate) no_land_last: u32,
}

impl LandGrid {
    pub(crate) fn new() -> LandGrid {
        LandGrid {
            grid: None,
            written: Vec::new(),
            taken: false,
            counts: Counts::default(),
            mark: Counts::default(),
            mark_table: [0; 3],
        }
    }

    /// A [`tag::LAND_GRID`] record. True when the grid changed, so that the caller takes the slots
    /// in this frame.
    pub(crate) fn record(&mut self, data: &[u8]) -> bool {
        let grid = if word(data, 0) == 1 {
            let origin = [word(data, 4) as i32, word(data, 8) as i32];
            let handles: Box<[u32; tag::LAND_GRID_SQUARES]> =
                Box::new(core::array::from_fn(|index| word(data, 12 + index * 4)));
            self.counts.grids += 1;
            self.counts.no_land_last = handles.iter().filter(|&&handle| handle == 0).count() as u32;
            Some((origin, handles))
        } else {
            self.counts.nones += 1;
            None
        };
        let changed = grid != self.grid;
        self.grid = grid;
        if self.grid.is_none() {
            self.taken = false;
        }
        changed
    }

    /// Whether the main view draws the land variants in this frame: the blend is on, the device
    /// has tier A, and the frame took the slots of a grid.
    pub(crate) fn active(&self) -> bool {
        self.taken
    }

    /// Takes the frame's slots of the grid's textures and writes the buffer when they changed.
    /// Nothing while the blend is off, on tier C or with no grid: then no texture of the grid
    /// takes a slot, and the grid is not active.
    pub(crate) fn take_slots(&mut self, renderer: &mut Renderer, mode: LandBlendMode) {
        self.taken = false;
        if mode == LandBlendMode::Off || renderer.tier == crate::request::TextureTier::C {
            return;
        }
        let Some((origin, handles)) = &self.grid else { return };
        let began = crate::ticks::now();
        let mut no_slot = 0;
        let slots = handles.iter().map(|&handle| {
            let slot = if handle != 0 { renderer.frame_texture_slot(handle) } else { 0 };
            no_slot += (handle != 0 && slot == 0) as u32;
            slot
        });
        let bytes = buffer_bytes(*origin, mode == LandBlendMode::Linear, slots);
        if bytes != self.written {
            renderer.queue.write_buffer(&renderer.land_grid_buffer, 0, &bytes);
            self.written = bytes;
            self.counts.writes += 1;
        }
        self.taken = true;
        let ticks = crate::ticks::now().saturating_sub(began);
        self.counts.frames += 1;
        self.counts.slot_ticks += ticks;
        self.counts.slot_ticks_most = self.counts.slot_ticks_most.max(ticks);
        self.counts.no_slot += no_slot as u64;
        self.counts.no_slot_last = no_slot;
    }

    /// One line of the counts since the last mark, the most textures of a frame
    /// (`most_frame_textures`, for the count with the setting off and on), and the table's land
    /// variants (`table`).
    pub(crate) fn mark_line(&mut self, most_frame_textures: u32, table: &RetainedCounts) -> String {
        let (now, before) = (self.counts, core::mem::replace(&mut self.mark, self.counts));
        let table_now = [table.land_variants_drawn, table.land_passes_left, table.land_other_forms];
        let table_before = core::mem::replace(&mut self.mark_table, table_now);
        let frames = now.frames - before.frames;
        let micros = |ticks: u64| crate::ticks::duration(ticks).as_secs_f64() * 1e6;
        format!(
            "land grid: {} grids and {} nones; slots taken in {} frames, {:.1} us a frame (most {:.1} us since the start); \
             buffer writes {}; squares with no slot {} (last frame {}); squares with no land {}; the most textures of a frame {}; \
             land variants {} (drawn {} in the main view, pass slots left out {}); land instances of another form {}",
            now.grids - before.grids,
            now.nones - before.nones,
            frames,
            micros(now.slot_ticks - before.slot_ticks) / frames.max(1) as f64,
            micros(now.slot_ticks_most),
            now.writes - before.writes,
            now.no_slot - before.no_slot,
            now.no_slot_last,
            now.no_land_last,
            most_frame_textures,
            table.land_variants,
            table_now[0] - table_before[0],
            table_now[1] - table_before[1],
            table_now[2] - table_before[2]
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(origin: [i32; 2], handle: u32) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&origin[0].to_le_bytes());
        data.extend_from_slice(&origin[1].to_le_bytes());
        for _ in 0..tag::LAND_GRID_SQUARES {
            data.extend_from_slice(&handle.to_le_bytes());
        }
        data
    }

    #[test]
    fn a_record_keeps_the_grid_and_none_drops_it() {
        let mut grid = LandGrid::new();
        assert!(grid.record(&record([-48, -160], 7)));
        assert_eq!(grid.grid.as_ref().unwrap().0, [-48, -160]);
        // The same grid again is no change.
        assert!(!grid.record(&record([-48, -160], 7)));
        assert!(grid.record(&0u32.to_le_bytes()));
        assert!(grid.grid.is_none());
        assert_eq!((grid.counts.grids, grid.counts.nones), (2, 1));
    }

    #[test]
    fn the_squares_with_no_land_are_counted() {
        let mut grid = LandGrid::new();
        let mut data = record([0, 0], 7);
        data[12..16].copy_from_slice(&0u32.to_le_bytes());
        grid.record(&data);
        assert_eq!(grid.counts.no_land_last, 1);
    }

    /// "None" ends the grid's frame at once: the main view draws no variant after it.
    #[test]
    fn none_makes_the_grid_inactive() {
        let mut grid = LandGrid::new();
        grid.record(&record([0, 0], 7));
        grid.taken = true;
        assert!(grid.active());
        grid.record(&0u32.to_le_bytes());
        assert!(!grid.active());
    }

    /// The grid's side in squares.
    const SIDE: i32 = 48;

    /// The colour of the texture in frame slot `slot`: each channel differs between the slots.
    fn colour(slot: u32) -> [u8; 4] {
        [
            (slot * 23 + 20) as u8,
            (255 - slot * 19) as u8,
            (slot * 61 + 7) as u8,
            (255 - slot * 10) as u8,
        ]
    }

    /// The CPU twin of `land_texel` in `shader.wgsl`: the slot of each of the 4 squares from the
    /// grid (`slots` from `origin`; 0 outside it), the own colour where the slot is 0, the mix of
    /// [`crate::land_blend`] by its weights.
    fn twin(origin: [i32; 2], slots: &[u32], square: [i32; 2], uv: [f32; 2], linear: bool) -> [f32; 4] {
        let rgba = |slot: u32| colour(slot).map(|channel| f32::from(channel) / 255.0);
        let slot_of = |at: [i32; 2]| {
            let [x, y] = [at[0] - origin[0], at[1] - origin[1]];
            if (0..SIDE).contains(&x) && (0..SIDE).contains(&y) {
                slots[(y * SIDE + x) as usize]
            } else {
                0
            }
        };
        let own = rgba(slot_of(square));
        let blend = crate::land_blend(uv);
        let mut sum = [0.0f32; 4];
        for (offset, weight) in blend.squares.iter().zip(blend.weights) {
            let slot = slot_of([square[0] + offset[0], square[1] + offset[1]]);
            let mut sample = if slot == 0 { own } else { rgba(slot) };
            if linear {
                for channel in &mut sample[..3] {
                    *channel = channel.powf(2.2);
                }
            }
            for (total, value) in sum.iter_mut().zip(sample) {
                *total += value * weight;
            }
        }
        if linear {
            for channel in &mut sum[..3] {
                *channel = channel.powf(1.0 / 2.2);
            }
        }
        sum
    }

    /// The land read of `shader.wgsl` (`land_texel`, its text between the marks) on a GPU equals
    /// its CPU twin to 1/255 in the values of the scene and in linear light (W811 step 4). The
    /// grid has a 3 x 3 block of 9 textures. The reads:
    /// - the centre square of the block at 64 points, where each neighbour has a texture;
    /// - the block's corner square, whose neighbours on the far sides have no land (slot 0);
    /// - squares at two corners of the grid, whose neighbours are outside it.
    ///
    /// Where a neighbour has no land or is outside the grid, the read takes the own colour. The
    /// null: at the centre square, the twin differs from the own colour by more than 8/255 at
    /// some points, so a read of the own square only fails the test. Needs a GPU with the binding
    /// arrays: `cargo test -p nirender-host -- --ignored land_read`.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_land_read_equals_its_cpu_twin() {
        use crate::data::{DrawData, RECORD_SIZE};
        use crate::objects::CreateView;
        use bytemuck::Zeroable;

        let shader = include_str!("shader.wgsl");
        let item = |head: &str| {
            let item = &shader[shader.find(head).unwrap_or_else(|| panic!("{head}"))..];
            item[..item.find("\n}\n").unwrap() + 3].to_string()
        };
        let constant = {
            let line = &shader[shader.find("const RECORD_STAGES").expect("the constant")..];
            &line[..line.find('\n').unwrap() + 1]
        };
        let read = {
            let (begin, end) = ("// LAND READ BEGIN", "// LAND READ END");
            assert_eq!((shader.matches(begin).count(), shader.matches(end).count()), (1, 1));
            &shader[shader.find(begin).unwrap()..shader.find(end).unwrap()]
        };
        // The read by slot of tier A (`request::texture_access_wgsl`), which `land_texel` calls.
        let access = crate::request::texture_access_wgsl(crate::request::TextureTier::A);
        let slot_read = access
            .lines()
            .find(|line| line.starts_with("fn slot_map_grad("))
            .expect("the read by slot");
        let source = format!(
            "enable wgpu_binding_array;\n{constant}{stage}{draw}{blend}\n\
             @group(0) @binding(8) var<storage, read> draws: array<Draw>;\n\
             @group(1) @binding(0) var textures: binding_array<texture_2d<f32>>;\n\
             @group(1) @binding(1) var samplers: binding_array<sampler>;\n\
             {slot_read}\n\
             var<private> record: u32;\n\
             var<private> first_stage_dx: vec2f;\n\
             var<private> first_stage_dy: vec2f;\n\
             fn read_scale() -> f32 {{ return 1.0; }}\n\
             struct Point {{ uv: vec2f, record: u32, unused: u32 }}\n\
             @group(0) @binding(0) var<storage, read> points: array<Point>;\n\
             @group(0) @binding(1) var<storage, read_write> out: array<vec4f>;\n\
             {read}\n\
             @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3u) {{\n\
             \x20   let point = points[id.x];\n\
             \x20   record = point.record;\n\
             \x20   let first = draws[record].stages[0];\n\
             \x20   let own = textureSampleLevel(textures[first.slots.x], samplers[first.slots.y], point.uv, 0.0);\n\
             \x20   out[id.x] = land_texel(point.uv, own);\n\
             }}\n",
            stage = item("struct Stage {"),
            draw = item("struct Draw {"),
            blend = crate::LAND_BLEND_WGSL,
        );

        // The grid: the origin below 0, the 3 x 3 block of slots 1 to 9 around `centre`, and slot 4
        // at the two corners of the grid that the reads take.
        let origin = [-3, 5];
        let centre = [origin[0] + 10, origin[1] + 20];
        let mut slots = vec![0u32; tag::LAND_GRID_SQUARES];
        let at = |square: [i32; 2]| ((square[1] - origin[1]) * SIDE + square[0] - origin[0]) as usize;
        for dy in -1..=1 {
            for dx in -1..=1 {
                slots[at([centre[0] + dx, centre[1] + dy])] = (1 + (dy + 1) * 3 + dx + 1) as u32;
            }
        }
        let last = [origin[0] + SIDE - 1, origin[1] + SIDE - 1];
        slots[at(last)] = 4;
        slots[at(origin)] = 4;

        // The records: the centre square, the block's corner, the grid's last square, the
        // origin. Stage 0 reads the texture of the record's own square.
        let squares = [centre, [centre[0] + 1, centre[1] + 1], last, origin];
        let mut records = Vec::new();
        for square in squares {
            let mut data = DrawData::zeroed();
            data.counts[1] = 1;
            data.land = [square[0], square[1], 0, 0];
            data.stage_mut(0).slots = [slots[at(square)], 0, 0, 0];
            data.frame_records(&mut records);
        }
        assert_eq!(records.len(), squares.len() * RECORD_SIZE);

        // The points, each with its record and whether all its neighbours have no land or are
        // outside the grid: 64 at the centre square; the 4 quarters of the block's corner (only
        // the quarter away from the block has no neighbour with land); the quarter of each corner
        // of the grid toward the outside.
        let mut points: Vec<([f32; 2], u32, bool)> = (0..64)
            .map(|k| ([((k % 8) as f32 + 0.5) / 8.0, ((k / 8) as f32 + 0.5) / 8.0], 0, false))
            .collect();
        points.extend(
            [
                ([0.1, 0.1], false),
                ([0.9, 0.1], false),
                ([0.1, 0.9], false),
                ([0.9, 0.9], true),
            ]
            .map(|(uv, own)| (uv, 1, own)),
        );
        points.extend([([0.9, 0.8], 2, true), ([0.1, 0.2], 3, true)]);
        let point_bytes: Vec<u8> = points
            .iter()
            .flat_map(|(uv, record, _)| [uv[0].to_bits(), uv[1].to_bits(), *record, 0])
            .flat_map(u32::to_le_bytes)
            .collect();

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let arrays = crate::request::required_features_of(crate::request::TextureTier::A)
            - crate::request::required_features_of(crate::request::TextureTier::C);
        if !adapter.features().contains(arrays) {
            eprintln!("the adapter has no binding arrays: tier C has no land variant");
            return;
        }
        let descriptor = wgpu::DeviceDescriptor {
            required_features: arrays,
            required_limits: wgpu::Limits {
                max_binding_array_elements_per_shader_stage: 11,
                max_binding_array_sampler_elements_per_shader_stage: 1,
                ..wgpu::Limits::default()
            },
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&descriptor))
            .map(crate::queue::Queue::pair)
            .expect("a device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("the land read"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let buffer = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let buffer_layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("the records and the grid"),
            entries: &[buffer(0, true), buffer(1, false), buffer(8, true), buffer(15, true)],
        });
        let array_layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("the arrays"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: std::num::NonZeroU32::new(10),
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: std::num::NonZeroU32::new(1),
                },
            ],
        });
        let layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("the land read"),
            bind_group_layouts: &[Some(&buffer_layout), Some(&array_layout)],
            immediate_size: 0,
        });
        let pipeline = device.counted_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("the land read"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });

        let textures: Vec<wgpu::Texture> = (0..10)
            .map(|slot| {
                device.counted_texture_with_data(
                    &queue,
                    &wgpu::TextureDescriptor {
                        label: Some("a texture of one colour"),
                        size: wgpu::Extent3d {
                            width: 1,
                            height: 1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    &colour(slot),
                )
            })
            .collect();
        let views: Vec<wgpu::TextureView> = textures
            .iter()
            .map(|texture| texture.counted_view(&Default::default()))
            .collect();
        let view_refs: Vec<&wgpu::TextureView> = views.iter().collect();
        let sampler = device.counted_sampler(&wgpu::SamplerDescriptor::default());
        let storage = |label, contents: &[u8]| {
            device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        let record_buffer = storage("the records", &records);
        let point_buffer = storage("the points", &point_bytes);
        let out_size = (points.len() * 16) as u64;
        let out = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("the reads"),
            size: out_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("the reads back"),
            size: out_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let array_group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("the arrays"),
            layout: &array_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureViewArray(&view_refs),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::SamplerArray(&[&sampler]),
                },
            ],
        });

        let mut fails = Vec::new();
        let mut differs = 0;
        for linear in [false, true] {
            let grid = storage("the land grid", &buffer_bytes(origin, linear, slots.iter().copied()));
            let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("the records and the grid"),
                layout: &buffer_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: point_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: out.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: record_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 15,
                        resource: grid.as_entire_binding(),
                    },
                ],
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.set_bind_group(1, &array_group, &[]);
                pass.dispatch_workgroups(points.len() as u32, 1, 1);
            }
            encoder.copy_buffer_to_buffer(&out, 0, &readback, 0, out_size);
            queue.submit([encoder.finish()]);
            readback
                .slice(..)
                .map_async(wgpu::MapMode::Read, |result| result.expect("the readback maps"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
            let got: Vec<[f32; 4]> =
                bytemuck::cast_slice(&readback.slice(..).get_mapped_range().expect("the readback")).to_vec();
            readback.unmap();

            let largest = |a: &[f32; 4], b: &[f32; 4]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            for ((uv, record, own_only), read) in points.iter().zip(&got) {
                let square = squares[*record as usize];
                let wanted = twin(origin, &slots, square, *uv, linear);
                if largest(read, &wanted) > 1.0 / 255.0 {
                    fails.push(format!(
                        "linear {linear}, square {square:?}, uv {uv:?}: read {read:?}, twin {wanted:?}"
                    ));
                }
                let own = colour(slots[at(square)]).map(|channel| f32::from(channel) / 255.0);
                if *own_only && largest(read, &own) > 1.0 / 255.0 {
                    fails.push(format!(
                        "linear {linear}, square {square:?}, uv {uv:?}: read {read:?}, not the own colour {own:?}"
                    ));
                }
                if *record == 0 && largest(&wanted, &own) > 8.0 / 255.0 {
                    differs += 1;
                }
            }
        }
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        assert!(differs > 0, "the null cannot show: the twin is the own colour at every point");
        assert!(fails.is_empty(), "{}", fails.join("\n"));
    }
}
