//! The tail batch of the made mip levels (W762; the design "a frame cost of the made mip levels
//! that follows the block budget" v1, verdicts 1014, 1016 and 1021).
//!
//! The per-level path ([`super::make_level`]) has a fixed cost for each level: a target texture,
//! buffers, bind groups, a compute pass, a copy, and the clears of new resources. For the small
//! levels that cost is most of the work. The tail of a texture is its levels whose larger side is
//! [`TAIL_SIDE`] or less. One batch makes the tails of many textures:
//!
//! 1. one copy of each texture's level above its tail into the source atlas;
//! 2. one dispatch of [`TAIL`], one workgroup for each texture: each level from the one above,
//!    with the filter of [`super::FILTER`], into the output atlas;
//! 3. one encoder dispatch for each block format, over that format's region of the output atlas;
//! 4. the opaque pass over the BC1 region;
//! 5. one copy of each level from the blocks into its texture.
//!
//! The `Rgba8` levels of small textures (design 4.7, [`TailFormat::Rgba8`]) are a second family,
//! in batches and atlases of their own: the tail starts at level 1, the source is level 0 of the
//! texture, the atlases are `Rgba8Unorm`, there is no encoder (steps 3 and 4), and step 5 copies
//! each level from the output atlas.
//!
//! The atlases and the buffers stay while jobs wait ([`TailAtlas`]), so wgpu clears them once.

use super::{level_blocks, level_side, physical, Block, FrameCounts, Job, Pipelines, Storage, FILTER};
use crate::objects::{Create, CreateView};

/// The larger side of the levels of a tail (design 4.1). From the layout of the encoder's rows: a
/// BC1 level under 128 texels is encoded wider than itself ([`super::level_layout`]); and one
/// workgroup of 256 invocations (WebGPU's default limit) makes a level of 64 x 64 at 16 texels an
/// invocation.
pub(crate) const TAIL_SIDE: u32 = 64;

/// The most levels of a tail: 64 down to 1.
const TAIL_LEVELS: usize = 7;

/// The width of the atlases: the BC1 region, 32 blocks of 8 bytes in a row of 256 bytes.
const ATLAS_WIDTH: u32 = 128;

/// The words of one texture's facts in the storage buffer of [`TAIL`] (its struct `Tail`).
const FACT_WORDS: usize = 12 + 4 * TAIL_LEVELS;

/// The kernel of the tails, after [`super::FILTER`] ([`tail_shaders`]).
const TAIL: &str = r"
struct Tail {
    // The first row of the source level in the source atlas, the number of levels of the tail,
    // the role code, the width of the format's region in the output atlas.
    head: vec4u,
    // The size of the source level; the first element of the texture's scratch; the elements of
    // one half of its scratch (the texels of its first level).
    source: vec4u,
    // The bias of the encoder (`Block::bias`): each level holds its values plus this, the source
    // level too.
    bias: vec4f,
    // Each level: its size, its rows in the output atlas (its physical height), its first row.
    levels: array<vec4u, 7>,
}
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var atlas: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<storage, read> tails: array<Tail>;
@group(0) @binding(3) var<storage, read_write> scratch: array<vec4f>;

// A texel of the level above `level`, at `p` clamped to its size `size`, with no bias: the
// source atlas for the first level, else the texture's half of the scratch that the level above
// wrote.
fn above_texel(job: Tail, level: u32, size: vec2u, p: vec2u) -> vec4f {
    let q = min(p, size - vec2u(1u));
    if level == 0u {
        return textureLoad(source, vec2u(q.x, job.head.x + q.y), 0) - job.bias;
    }
    let half = (level - 1u) % 2u;
    return scratch[job.source.z + half * job.source.w + q.y * size.x + q.x] - job.bias;
}

// The levels of the tail of one texture. A texel past the level's own size (the level is written
// across its region and at the size of its blocks) repeats its last column or row, as `shrink`
// does.
@compute @workgroup_size(256)
fn make_tails(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) local: u32) {
    let job = tails[group.x];
    let width = job.head.w;
    var above = job.source.xy;
    for (var level = 0u; level < job.head.y; level++) {
        let facts = job.levels[level];
        let size = facts.xy;
        for (var i = local; i < width * facts.z; i += 256u) {
            let id = vec2u(i % width, i / width);
            let p = 2u * min(id, size - vec2u(1u));
            let a = above_texel(job, level, above, p);
            let b = above_texel(job, level, above, p + vec2u(1u, 0u));
            let c = above_texel(job, level, above, p + vec2u(0u, 1u));
            let d = above_texel(job, level, above, p + vec2u(1u, 1u));
            let value = filtered(job.head.z, a, b, c, d) + job.bias;
            textureStore(atlas, vec2u(id.x, facts.w + id.y), stored(value));
            if id.x < size.x && id.y < size.y {
                scratch[job.source.z + (level % 2u) * job.source.w + id.y * size.x + id.x] = kept(value);
            }
        }
        // The next level reads this one from the scratch.
        storageBarrier();
        workgroupBarrier();
        above = size;
    }
}

// The value that the atlas stores, and the value that the next level reads: one exact
// Rgba16Float value, as the per-level path stores it (`as_half`).
fn stored(value: vec4f) -> vec4f {
    return as_half(value);
}
fn kept(value: vec4f) -> vec4f {
    return as_half(value);
}
";

/// The texts of [`TAIL`] that [`small_tail_shaders`] replaces.
const TAIL_FORMAT: &str = "texture_storage_2d<rgba16float, write>";
const TAIL_SOURCE: &str = "return textureLoad(source, vec2u(q.x, job.head.x + q.y), 0) - job.bias;";
const TAIL_STORED: &str = "fn stored(value: vec4f) -> vec4f {\n    return as_half(value);\n}";
const TAIL_KEPT: &str = "fn kept(value: vec4f) -> vec4f {\n    return as_half(value);\n}";

/// The shaders of the tail batch: [`super::FILTER`] and [`TAIL`].
pub(super) fn tail_shaders() -> String {
    format!("{FILTER}{TAIL}")
}

/// The tail kernel of the `Rgba8Unorm` levels of small textures: an `Rgba8Unorm` atlas, each
/// byte by the rule of [`super::FILTER`] (`to_byte`, `byte_stored`), and each byte read as
/// `read_byte` and kept as `byte_value`, as the per-level path of small textures does
/// (`super::small_shaders`).
pub(super) fn small_tail_shaders() -> String {
    let shaders = tail_shaders();
    for text in [TAIL_FORMAT, TAIL_SOURCE, TAIL_STORED, TAIL_KEPT] {
        assert_eq!(shaders.matches(text).count(), 1, "{text}");
    }
    shaders
        .replace(TAIL_FORMAT, "texture_storage_2d<rgba8unorm, write>")
        .replace(
            TAIL_SOURCE,
            "return read_byte(textureLoad(source, vec2u(q.x, job.head.x + q.y), 0)) - job.bias;",
        )
        .replace(
            TAIL_STORED,
            "fn stored(value: vec4f) -> vec4f {\n    return byte_stored(to_byte(value));\n}",
        )
        .replace(
            TAIL_KEPT,
            "fn kept(value: vec4f) -> vec4f {\n    return byte_value(to_byte(value));\n}",
        )
}

/// [`tail_shaders`] with no rounding to `Rgba16Float` between the levels: the null of the test of
/// the rounding (design T2).
#[cfg(test)]
pub(super) fn tail_shaders_without_rounding() -> String {
    let shaders = tail_shaders();
    let rounding = "    return as_half(value);\n}";
    assert_eq!(shaders.matches(rounding).count(), 2);
    shaders.replace(rounding, "    return value;\n}")
}

/// The first level of the tail of a `width` x `height` texture: the first level whose larger side
/// is [`TAIL_SIDE`] or less, and not before level 2: level 1 reads the block texture itself, so
/// the source of each tail is an `Rgba16Float` level of the per-level path (design 4.1).
pub(crate) fn tail_start(width: u32, height: u32) -> u32 {
    let first = (0..)
        .find(|&level| level_side(width, level).max(level_side(height, level)) <= TAIL_SIDE)
        .expect("a level of side 1");
    first.max(2)
}

/// The width of a format's region in the output atlas: a row of blocks of 256 bytes, so that a
/// copy of a level takes the rows as they are (wgpu's COPY_BYTES_PER_ROW_ALIGNMENT).
pub(crate) fn region_width(block: Block) -> u32 {
    wgpu::COPY_BYTES_PER_ROW_ALIGNMENT / block.bytes() * 4
}

/// The format of a tail: the blocks of a block format, from the encoder, or the `Rgba8Unorm`
/// texels of a small texture (the design's 4.7), with no encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TailFormat {
    Blocks(Block),
    Rgba8,
}

impl TailFormat {
    /// The index of the format's region in a batch: BC1, BC2, BC3, then `Rgba8`.
    fn index(self) -> usize {
        match self {
            TailFormat::Blocks(block) => block.index(),
            TailFormat::Rgba8 => 3,
        }
    }

    /// The width of the format's region in the output atlas: [`region_width`] for blocks, and
    /// [`TAIL_SIDE`] for `Rgba8` (each level is copied as it is).
    pub(crate) fn region_width(self) -> u32 {
        match self {
            TailFormat::Blocks(block) => region_width(block),
            TailFormat::Rgba8 => TAIL_SIDE,
        }
    }

    /// The rows that a level `side` texels high takes in an atlas: whole blocks for blocks.
    fn rows_of(self, side: u32) -> u32 {
        match self {
            TailFormat::Blocks(_) => physical(side),
            TailFormat::Rgba8 => side,
        }
    }

    /// The bias of the encoder (`Block::bias`): none for `Rgba8`.
    fn bias(self) -> [f32; 4] {
        match self {
            TailFormat::Blocks(block) => block.bias(),
            TailFormat::Rgba8 => [0.0; 4],
        }
    }
}

/// A texture whose tail waits for a batch: its size, its level count and its format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TailJob {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) levels: u32,
    pub(crate) format: TailFormat,
}

impl TailJob {
    pub(super) fn of(job: &Job) -> TailJob {
        TailJob {
            width: job.texture.width(),
            height: job.texture.height(),
            levels: job.texture.mip_level_count(),
            format: match job.storage {
                Storage::Blocks(block) => TailFormat::Blocks(block),
                Storage::Rgba8 => TailFormat::Rgba8,
            },
        }
    }

    /// The first level of the tail: level 1 of a small texture, whose level 0 is unpacked.
    pub(crate) fn start(self) -> u32 {
        match self.format {
            TailFormat::Blocks(_) => tail_start(self.width, self.height),
            TailFormat::Rgba8 => 1,
        }
    }

    /// The rows of each level of the tail in the output atlas.
    fn level_rows(self) -> impl Iterator<Item = u32> {
        (self.start()..self.levels).map(move |level| self.format.rows_of(level_side(self.height, level)))
    }

    /// The rows of the tail in the output atlas.
    pub(crate) fn rows(self) -> u32 {
        self.level_rows().sum()
    }

    /// The source of the tail, the level above it: its size and the size that its copy takes.
    fn source(self) -> ([u32; 2], [u32; 2]) {
        let level = self.start() - 1;
        let size = [level_side(self.width, level), level_side(self.height, level)];
        (size, size.map(|side| self.format.rows_of(side)))
    }

    /// The texels of one half of the scratch: the first level of the tail.
    fn half(self) -> u32 {
        level_side(self.width, self.start()) * level_side(self.height, self.start())
    }

    /// The blocks of the levels of the tail ([`level_blocks`]).
    pub(crate) fn level_blocks(self) -> u32 {
        (self.start()..self.levels)
            .map(|level| level_blocks(self.width, self.height, level))
            .sum()
    }

    /// The charge of the tail (design 4.3): the blocks that the encoder writes, its rows of blocks
    /// at the width of its region; for `Rgba8` the blocks of its levels, as on the per-level path.
    pub(crate) fn charge(self) -> u32 {
        match self.format {
            TailFormat::Blocks(_) => self.rows() / 4 * (self.format.region_width() / 4),
            TailFormat::Rgba8 => self.level_blocks(),
        }
    }
}

/// Where one tail of a batch goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TailPlace {
    /// The first row of its source level in the source atlas.
    pub(crate) source_y: u32,
    /// The first row of each of its levels in the output atlas.
    pub(crate) level_y: Vec<u32>,
    /// The first element of its scratch, and the elements of one half.
    pub(crate) scratch: u32,
    pub(crate) half: u32,
}

/// The layout of one batch: the tails it takes (the first `places.len()` that wait), and the
/// regions of the formats in the output atlas.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BatchLayout {
    pub(crate) places: Vec<TailPlace>,
    /// The first row and the rows of the BC1, BC2, BC3 and `Rgba8` regions ([`TailFormat::index`]).
    pub(crate) region_y: [u32; 4],
    pub(crate) region_rows: [u32; 4],
    pub(crate) source_rows: u32,
    pub(crate) scratch_elements: u32,
    pub(crate) charge: u32,
}

impl BatchLayout {
    /// The rows of the output atlas.
    pub(crate) fn rows(&self) -> u32 {
        self.region_rows.iter().sum()
    }
}

/// The limits of a batch.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BatchLimits {
    /// The blocks charged in the frame before the batch, and the budget (None with the drain).
    pub(crate) spent: u32,
    pub(crate) budget: Option<u32>,
    /// The most rows of an atlas: the device's `max_texture_dimension_2d`.
    pub(crate) rows: u32,
    /// The most elements of the scratch: the device's `max_storage_buffer_binding_size` / 16.
    pub(crate) scratch_elements: u32,
}

/// The layout of the next batch of the tails `waiting`, in their order: it takes tails until the
/// budget or a limit of the atlases ends. A frame that has spent nothing takes its first tail
/// whatever its charge, as the per-level path does with a large level.
pub(crate) fn batch_layout(waiting: impl IntoIterator<Item = TailJob>, limits: BatchLimits) -> BatchLayout {
    let mut taken = Vec::new();
    let (mut charge, mut rows, mut source_rows, mut scratch) = (0u32, 0u32, 0u32, 0u32);
    for tail in waiting {
        let next_charge = charge + tail.charge();
        let over_budget = limits
            .budget
            .is_some_and(|budget| limits.spent + charge > 0 && limits.spent + next_charge > budget);
        let next_rows = rows + tail.rows();
        let next_source_rows = source_rows + tail.source().1[1];
        let next_scratch = scratch + 2 * tail.half();
        if over_budget || next_rows > limits.rows || next_source_rows > limits.rows || next_scratch > limits.scratch_elements
        {
            break;
        }
        taken.push(tail);
        (charge, rows, source_rows, scratch) = (next_charge, next_rows, next_source_rows, next_scratch);
    }

    let mut layout = BatchLayout::default();
    for tail in &taken {
        layout.region_rows[tail.format.index()] += tail.rows();
    }
    let mut first_row = 0;
    for (y, rows) in layout.region_y.iter_mut().zip(layout.region_rows) {
        *y = first_row;
        first_row += rows;
    }
    let mut cursor = layout.region_y;
    for tail in &taken {
        let row = &mut cursor[tail.format.index()];
        let level_y = tail
            .level_rows()
            .map(|level_rows| {
                let y = *row;
                *row += level_rows;
                y
            })
            .collect();
        layout.places.push(TailPlace {
            source_y: layout.source_rows,
            level_y,
            scratch: layout.scratch_elements,
            half: tail.half(),
        });
        layout.source_rows += tail.source().1[1];
        layout.scratch_elements += 2 * tail.half();
    }
    layout.charge = charge;
    layout
}

/// The facts of [`TAIL`] for the tails of a batch, as words of its struct `Tail`.
fn tail_facts(tails: &[(TailJob, u32)], layout: &BatchLayout) -> Vec<u32> {
    let mut words = Vec::with_capacity(tails.len() * FACT_WORDS);
    for ((tail, role), place) in tails.iter().zip(&layout.places) {
        let (source_size, _) = tail.source();
        let format = tail.format;
        words.extend([place.source_y, tail.levels - tail.start(), *role, format.region_width()]);
        words.extend([source_size[0], source_size[1], place.scratch, place.half]);
        words.extend(format.bias().map(f32::to_bits));
        let mut levels = [0u32; 4 * TAIL_LEVELS];
        for ((index, level), y) in (tail.start()..tail.levels).enumerate().zip(&place.level_y) {
            let size = [level_side(tail.width, level), level_side(tail.height, level)];
            levels[4 * index..4 * index + 4].copy_from_slice(&[size[0], size[1], format.rows_of(size[1]), *y]);
        }
        words.extend(levels);
    }
    words
}

/// The atlases and the buffers of the batches, kept while jobs wait (design 4.4): a kept resource
/// is cleared by wgpu once, at its first use.
pub(super) struct TailAtlas {
    /// The levels above the tails: `Rgba16Float`, or `Rgba8Unorm` for small textures.
    source: wgpu::Texture,
    /// The levels of the tails, in the format of `source`, the regions of the formats one under
    /// the other.
    atlas: wgpu::Texture,
    /// The levels of each texture's tail as `vec4f`, two halves: the level above for the next one.
    scratch: wgpu::Buffer,
    /// The blocks of the regions, rows of 256 bytes; None for small textures.
    blocks: Option<wgpu::Buffer>,
}

impl TailAtlas {
    /// The bytes of the atlas: its two textures and its two buffers.
    pub(super) fn bytes(&self) -> u64 {
        let textures = super::texture_bytes(&self.source) + super::texture_bytes(&self.atlas);
        textures + self.scratch.size() + self.blocks.as_ref().map_or(0, wgpu::Buffer::size)
    }

    /// The atlas for `layout`: the kept one, or a new one with twice the room where it is too small.
    /// `small`: the atlas of the `Rgba8` tails of small textures, a family of its own (the atlas
    /// of a family is kept in its own `kept`).
    fn fit<'a>(kept: &'a mut Option<TailAtlas>, device: &wgpu::Device, layout: &BatchLayout, small: bool) -> &'a TailAtlas {
        let (format, copied) = if small {
            (wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::COPY_SRC)
        } else {
            // The encoder reads the atlas.
            (wgpu::TextureFormat::Rgba16Float, wgpu::TextureUsages::TEXTURE_BINDING)
        };
        let most_rows = device.limits().max_texture_dimension_2d;
        let room = |need: u32| need.max(4).next_power_of_two();
        let fits = kept.as_ref().is_some_and(|kept| {
            kept.source.height() >= layout.source_rows
                && kept.atlas.height() >= layout.rows()
                && kept.scratch.size() >= u64::from(layout.scratch_elements) * 16
        });
        if !fits {
            let texture = |label, rows: u32, usage| {
                device.counted_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: ATLAS_WIDTH,
                        height: room(rows).min(most_rows),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            };
            let old = kept.take();
            let source_rows = layout.source_rows.max(old.as_ref().map_or(0, |o| o.source.height()));
            let rows = layout.rows().max(old.as_ref().map_or(0, |o| o.atlas.height()));
            let most_scratch = device.limits().max_storage_buffer_binding_size;
            let scratch = (u64::from(room(layout.scratch_elements)) * 16).min(most_scratch);
            let scratch = scratch.max(old.as_ref().map_or(0, |o| o.scratch.size()));
            let atlas_rows = room(rows).min(most_rows);
            *kept = Some(TailAtlas {
                source: texture(
                    "made levels, the source atlas",
                    source_rows,
                    wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                ),
                atlas: texture(
                    "made levels, the tail atlas",
                    rows,
                    wgpu::TextureUsages::STORAGE_BINDING | copied,
                ),
                scratch: device.counted_buffer(&wgpu::BufferDescriptor {
                    label: Some("made levels, the scratch of the tails"),
                    size: scratch,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                }),
                blocks: (!small).then(|| {
                    device.counted_buffer(&wgpu::BufferDescriptor {
                        label: Some("made levels, the blocks of the tails"),
                        // A row of blocks (4 rows of texels) is 256 bytes.
                        size: u64::from(atlas_rows) * 64,
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: false,
                    })
                }),
            });
        }
        kept.as_ref().expect("the atlas")
    }
}

/// One batch: its tails, each with its role code, and their places.
pub(super) struct Batch {
    pub(super) tails: Vec<(TailJob, u32)>,
    pub(super) layout: BatchLayout,
}

/// Makes the tails of `jobs` (each at its first tail level) into `encoder`, as `batch` says.
pub(super) fn make_tails(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipelines: &Pipelines,
    kept: &mut Option<TailAtlas>,
    jobs: &mut [Job],
    batch: &Batch,
    work: &mut FrameCounts,
) {
    let Batch { tails, layout } = batch;
    // A batch holds one family: the block formats, or the `Rgba8` tails of small textures.
    let small = tails.first().is_some_and(|(tail, _)| tail.format == TailFormat::Rgba8);
    assert!(tails.iter().all(|(tail, _)| (tail.format == TailFormat::Rgba8) == small));
    let atlas = TailAtlas::fit(kept, device, layout, small);
    let tail_pipeline = if small {
        &pipelines.small.as_ref().expect("the pipelines of small textures").tail
    } else {
        &pipelines.tail
    };

    // 1. The level above each tail into the source atlas: a made `Rgba16Float` level for
    // blocks, level 0 of the texture itself for `Rgba8`.
    for ((job, (tail, _)), place) in jobs.iter().zip(tails).zip(&layout.places) {
        let above = match tail.format {
            TailFormat::Blocks(_) => job.above.as_ref().expect("the level above a tail is a made level"),
            TailFormat::Rgba8 => &job.texture,
        };
        let (_, physical_size) = tail.source();
        encoder.copy_texture_to_texture(
            above.as_image_copy(),
            wgpu::TexelCopyTextureInfo {
                texture: &atlas.source,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: place.source_y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: physical_size[0],
                height: physical_size[1],
                depth_or_array_layers: 1,
            },
        );
        work.copies += 1;
    }

    // 2. The kernel.
    let facts = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("made levels, the facts of the tails"),
        contents: bytemuck::cast_slice(&tail_facts(tails, layout)),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let source_view = atlas.source.counted_view(&Default::default());
    let atlas_view = atlas.atlas.counted_view(&Default::default());
    let tail_group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("made levels, the tails"),
        layout: &tail_pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&source_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&atlas_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: facts.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: atlas.scratch.as_entire_binding(),
            },
        ],
    });

    // 3. The encoder over each region; 4. the opaque pass over the BC1 region. A batch of small
    // textures has no block region.
    let blocks = || atlas.blocks.as_ref().expect("the blocks of a block region");
    let regions: Vec<(Block, wgpu::BindGroup, u32)> = [Block::Bc1, Block::Bc2, Block::Bc3]
        .into_iter()
        .filter(|block| layout.region_rows[block.index()] > 0)
        .map(|block| {
            let (y, rows) = (layout.region_y[block.index()], layout.region_rows[block.index()]);
            // The encoder's uniform: width, height, texture_y_offset, blocks_offset in words
            // (bc1_to_5.wgsl:18). A row of blocks is 256 bytes, 64 words.
            let sizes = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("made levels, the sizes of a region"),
                contents: bytemuck::cast_slice(&[region_width(block), rows, y, y / 4 * 64]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("made levels, the encoder of a region"),
                layout: &pipelines.encoders[block.index()].get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&atlas_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: blocks().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: sizes.as_entire_binding(),
                    },
                ],
            });
            (block, group, rows)
        })
        .collect();
    // The BC1 region is first: its blocks start at 0, where the opaque pass reads.
    let bc1_blocks = layout.region_rows[Block::Bc1.index()] / 4 * (region_width(Block::Bc1) / 4);
    let opaque_group = (bc1_blocks > 0).then(|| {
        let count = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("made levels, the block count of the BC1 tails"),
            contents: bytemuck::cast_slice(&[bc1_blocks, 0, 0, 0]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("made levels, flat blocks of the tails"),
            layout: &pipelines.opaque.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: blocks().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: count.as_entire_binding(),
                },
            ],
        })
    });

    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("made levels, the tails"),
            timestamp_writes: None,
        });
        pass.set_pipeline(tail_pipeline);
        pass.set_bind_group(0, &tail_group, &[]);
        pass.dispatch_workgroups(tails.len() as u32, 1, 1);
        for (block, group, rows) in &regions {
            pass.set_pipeline(&pipelines.encoders[block.index()]);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups((region_width(*block) / 4).div_ceil(8), (rows / 4).div_ceil(8), 1);
        }
        if let Some(group) = &opaque_group {
            pass.set_pipeline(&pipelines.opaque);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(bc1_blocks.div_ceil(64), 1, 1);
        }
    }
    work.passes += 1;
    work.dispatches += 1 + regions.len() as u32 + u32::from(opaque_group.is_some());

    // 5. Each level into its texture: from the blocks, or for `Rgba8` from the atlas itself.
    for ((job, (tail, _)), place) in jobs.iter_mut().zip(tails).zip(&layout.places) {
        for (level, y) in (tail.start()..tail.levels).zip(&place.level_y) {
            let size = [level_side(tail.width, level), level_side(tail.height, level)];
            let destination = wgpu::TexelCopyTextureInfo {
                texture: &job.texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            };
            match tail.format {
                TailFormat::Blocks(_) => encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: blocks(),
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: u64::from(y / 4) * u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                            bytes_per_row: Some(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                            rows_per_image: None,
                        },
                    },
                    destination,
                    wgpu::Extent3d {
                        width: physical(size[0]),
                        height: physical(size[1]),
                        depth_or_array_layers: 1,
                    },
                ),
                TailFormat::Rgba8 => encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &atlas.atlas,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x: 0, y: *y, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    destination,
                    wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                ),
            }
            work.copies += 1;
            work.levels += 1;
        }
        job.next = tail.levels;
        job.above = None;
    }
    work.tail_textures += tails.len() as u32;
    work.batches += 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(width: u32, height: u32, block: Block) -> TailJob {
        TailJob {
            width,
            height,
            levels: super::super::full_levels(width, height),
            format: TailFormat::Blocks(block),
        }
    }

    const OPEN: BatchLimits = BatchLimits {
        spent: 0,
        budget: None,
        rows: 8192,
        scratch_elements: u32::MAX,
    };

    /// T1: the tail starts at the first level of 64 or less, not before level 2.
    #[test]
    fn the_tail_starts_at_the_first_level_of_64_or_less() {
        assert_eq!(tail_start(1024, 1024), 4);
        // Level 1 of 64 reads the block texture: the per-level path makes it.
        assert_eq!(tail_start(128, 128), 2);
        assert_eq!(tail_start(64, 64), 2);
        assert_eq!(tail_start(8, 8), 2);
        assert_eq!(tail_start(8, 512), 3);
        assert_eq!(tail_start(256, 64), 2);
        assert_eq!(tail_start(4096, 4096), 6);
        // A 1024 BC1 texture: levels 64 to 1, the rows 64 + 32 + 16 + 8 + 4 + 4 + 4 = 132, charged
        // 33 rows of blocks of 32 blocks: 1056. The per-level path charges 963: it encodes a level
        // of one row of blocks at its own width, and the batch encodes the region's width.
        let tail = job(1024, 1024, Block::Bc1);
        assert_eq!(tail.rows(), 132);
        assert_eq!(tail.charge(), 33 * 32);
        assert_eq!(job(1024, 1024, Block::Bc3).charge(), 33 * 16);
        // The design 4.7 example: a 64 x 64 BC1 texture, levels 16 down to 1 in the tail: 288.
        assert_eq!(job(64, 64, Block::Bc1).charge(), 288);
        assert_eq!(region_width(Block::Bc1), 128);
        assert_eq!(region_width(Block::Bc3), 64);
    }

    /// T1: the regions, the rows of each level, the source rows, the scratch, the charge.
    #[test]
    fn a_batch_puts_the_formats_in_regions_and_the_levels_in_rows() {
        let tails = [
            job(1024, 1024, Block::Bc3),
            job(64, 64, Block::Bc1),
            job(8, 512, Block::Bc1),
            job(256, 64, Block::Bc2),
        ];
        let layout = batch_layout(tails, OPEN);
        assert_eq!(layout.places.len(), 4);
        // BC1: the 64 texture (16 + 8 + 4 + 4 + 4 = 36 rows) and the 8 x 512 texture (levels 3 to
        // 9: 64 + 32 + 16 + 8 + 4 + 4 + 4 = 132 rows). BC2: the 256 x 64 texture, levels 2 to 8
        // of 16, 8, 4, 2, 1, 1, 1 rows of texels: 16 + 8 + 4 + 4 + 4 + 4 + 4 = 44 rows.
        assert_eq!(layout.region_rows, [36 + 132, 44, 132, 0]);
        assert_eq!(layout.region_y, [0, 168, 212, 344]);
        assert_eq!(layout.places[1].level_y, [0, 16, 24, 28, 32]);
        assert_eq!(layout.places[2].level_y, [36, 100, 132, 148, 156, 160, 164]);
        assert_eq!(layout.places[3].level_y, [168, 184, 192, 196, 200, 204, 208]);
        assert_eq!(layout.places[0].level_y, [212, 276, 308, 324, 332, 336, 340]);
        // Each level's first row is on a row of blocks, and each region a whole number of them.
        for place in &layout.places {
            assert!(place.level_y.iter().all(|y| y % 4 == 0));
        }
        // The sources: level 3 of 1024 (128 rows), level 1 of 64 (32), level 2 of 8 x 512 (128),
        // level 1 of 256 x 64 (32).
        let source_y: Vec<u32> = layout.places.iter().map(|p| p.source_y).collect();
        assert_eq!(source_y, [0, 128, 160, 288]);
        assert_eq!(layout.source_rows, 320);
        // The scratch: two halves of the first level of each tail.
        let scratch: Vec<(u32, u32)> = layout.places.iter().map(|p| (p.scratch, p.half)).collect();
        assert_eq!(scratch, [(0, 4096), (8192, 256), (8704, 64), (8832, 1024)]);
        assert_eq!(layout.charge, tails.iter().map(|t| t.charge()).sum::<u32>());
    }

    /// T1: a batch stops at the budget (but takes its first tail in a frame that spent nothing),
    /// at the most rows of the device, and at the most scratch.
    #[test]
    fn a_batch_stops_at_the_budget_and_at_the_device_limits() {
        let tail = job(1024, 1024, Block::Bc1);
        let many = [tail; 100];
        let budget = |spent, budget| BatchLimits {
            spent,
            budget: Some(budget),
            ..OPEN
        };
        assert_eq!(batch_layout(many, budget(0, 3 * 1056)).places.len(), 3);
        assert_eq!(batch_layout(many, budget(0, 3 * 1056 - 1)).places.len(), 2);
        assert_eq!(batch_layout(many, budget(0, 10)).places.len(), 1, "the first tail of a frame");
        assert_eq!(batch_layout(many, budget(1, 10)).places.len(), 0, "a frame that spent");
        assert_eq!(batch_layout(many, budget(65536 - 1056, 65536)).places.len(), 1);
        // 8192 rows: 62 tails of 132 rows.
        assert_eq!(batch_layout(many, OPEN).places.len(), 62);
        let rows = BatchLimits { rows: 2048, ..OPEN };
        assert_eq!(batch_layout(many, rows).places.len(), 15);
        let scratch = BatchLimits {
            scratch_elements: 5 * 8192,
            ..OPEN
        };
        assert_eq!(batch_layout(many, scratch).places.len(), 5);
    }

    /// The facts of a tail: the words of the struct `Tail` of the kernel.
    #[test]
    fn the_facts_of_a_tail_have_the_layout_of_the_kernel() {
        let tails = [(job(64, 64, Block::Bc1), 2)];
        let layout = batch_layout(tails.iter().map(|t| t.0), OPEN);
        let words = tail_facts(&tails, &layout);
        assert_eq!(words.len(), FACT_WORDS);
        assert_eq!(words[..8], [0, 5, 2, 128, 32, 32, 0, 256]);
        assert_eq!(words[8..12], Block::Bc1.bias().map(f32::to_bits));
        assert_eq!(words[12..16], [16, 16, 16, 0]);
        assert_eq!(words[28..32], [1, 1, 4, 32]);
        assert_eq!(words[32..], [0; 8]);
        // The kernel's struct: three vec4 and seven levels.
        assert!(TAIL.contains("levels: array<vec4u, 7>,"));
    }

    #[test]
    fn the_kernel_is_valid() {
        crate::assert_wgsl("made levels, the tails", &tail_shaders());
        crate::assert_wgsl("made levels, the tails of small textures", &small_tail_shaders());
    }

    /// 4.7: the tail of a small texture starts at level 1, its levels take their own rows (no
    /// blocks), its source is level 0, and it is charged the blocks of its levels.
    #[test]
    fn a_small_tail_starts_at_level_1_in_rows_of_texels() {
        let small = |width, height| TailJob {
            width,
            height,
            levels: super::super::full_levels(width, height),
            format: TailFormat::Rgba8,
        };
        let tail = small(64, 64);
        assert_eq!(tail.start(), 1);
        assert_eq!(tail.rows(), 32 + 16 + 8 + 4 + 2 + 1);
        assert_eq!(tail.source(), ([64, 64], [64, 64]));
        // Levels 32 to 1: 64 + 16 + 4 + 1 + 1 + 1 blocks.
        assert_eq!(tail.charge(), 87);
        assert_eq!(tail.charge(), tail.level_blocks());

        let layout = batch_layout([tail, small(8, 2)], OPEN);
        assert_eq!(layout.region_rows, [0, 0, 0, 63 + 1 + 1 + 1]);
        assert_eq!(layout.region_y, [0, 0, 0, 0]);
        assert_eq!(layout.places[1].level_y, [63, 64, 65]);
        assert_eq!(layout.places[1].source_y, 64);
        assert_eq!(layout.source_rows, 66);

        let tails = [(tail, 3)];
        let words = tail_facts(&tails, &batch_layout([tail], OPEN));
        assert_eq!(words[..8], [0, 6, 3, TAIL_SIDE, 64, 64, 0, 32 * 32]);
        assert_eq!(words[8..12], [0.0f32; 4].map(f32::to_bits));
        assert_eq!(words[12..16], [32, 32, 32, 0]);
        assert_eq!(words[32..36], [1, 1, 1, 62]);
    }
}
