//! The mip levels that the helper makes for a block texture with one level (W755; the design
//! "mip levels made on the GPU for one-level textures" v1, verdict 1003; the owner's D1128).
//!
//! Many texture files have only level 0 (9681 of the 12696 files of the PBR pack 53645; other
//! mods too). Without levels a texture gets no mip filter and no anisotropy, and its detail of
//! one or two pixels sparkles at distance (SPOTCHECK-1 F1). This module makes the missing levels
//! on the GPU, in the block format of the file, so the memory stays compressed:
//!
//! - `Renderer::texture` makes such a texture with all its levels, writes level 0, and puts a
//!   view of level 0 only in place: the first frame draws it as before. It queues a job here.
//!   The job waits for the texture's first use ([`MadeLevels::used`], W762): a draw outside the
//!   UI scene with a stage that reads its levels. A texture that only the UI draws gets none.
//! - At the start of a frame, [`MadeLevels::run`] makes levels within a budget of GPU time
//!   ([`Limit`], W770; the module `clock` measures and predicts it), or of blocks
//!   ([`BLOCKS_PER_FRAME`]) before the first reading and on a device with no time stamps in an
//!   encoder: each level from the one above by our filter (the role of the texture
//!   decides it, [`Role`]) into an `Rgba16Float` texture, then the block encoder of
//!   `block_compression` (MIT, a submodule: third_party/block_compression) writes its blocks
//!   into a buffer, and a copy puts them into the level.
//! - When a texture has all its levels, `Renderer` swaps its view for a view of all levels.
//!
//! A bump map ([`Role::Bump`]: the bump slot of a material, `Renderer::mark_bump`) gets its levels
//! as `Rgba8Unorm` in a texture of its own, not as blocks ([`Storage`]; verdict 1017). The device
//! reads its texels as data (two offsets and a luminance), and the blocks of a made level moved
//! them by up to 123 of 255 (handle 3251 of tour 3, stop 15). A pass unpacks level 0 from the
//! blocks of the texture (the GPU decodes them), and the filter makes each level below from the
//! level above, with no encoder and no temporaries. The texture of the handle stays: the game
//! writes its level 0 again there.
//!
//! A job goes when its texture is freed, made again or written again (`forget`): the next job
//! of the handle starts over. The pictures of a replay are the same each time: a replay makes all
//! the queued levels in each frame, with no budget (`cli.rs`). A replay with
//! `MGE_XE_MADE_LEVELS=budget` has the time budget, so its frames to the last swap can change
//! from run to run (the W770 design, section 5).

use std::collections::VecDeque;
use std::sync::mpsc;

use rustc_hash::FxHashMap;

use crate::objects::{Create, CreateView};

mod clock;
mod tail;

#[cfg(test)]
pub(crate) use tail::tail_start;

/// The most blocks of made levels in one frame: the blocks that the encoder writes
/// ([`encoded_blocks`]). A level larger than this runs alone in its frame. The fallback of the
/// time budget ([`Limit::Blocks`]): before the first reading, and on a device with no time stamps
/// in an encoder. A start value from one PC (the W770 design, section 4): a block count does not
/// limit the GPU time of a frame, as each level also has a fixed cost, and the cost of 65536
/// blocks rose from 0.31 to 3.8 ms in the replays of a town load
/// (E:/nirender-keep/w755-mips-2026-12-10/NUMBERS.txt).
pub(crate) const BLOCKS_PER_FRAME: u32 = 65536;

/// The GPU time of a frame's made levels where the fill stops, in ms, unless
/// `MGE_XE_MADE_LEVELS_MS` sets another (the W770 design, 2.3): a share of a frame, the same on
/// each GPU. The owner's D1183 after the measurement M4: the live default, with the start guard
/// ([`clock::Reach`]) and the blocks as the fallback; the player sets it (`render.mip_budget_ms`).
/// The fill aims under it by a margin ([`clock::CostModel::margin`]).
pub(crate) const TARGET_MS: f64 = 0.5;

/// Where the fill of a frame stops ([`MadeLevels::run`] and the batches).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Limit {
    /// No stop: [`MadeLevels::drain`]. Only the cap of the temporaries acts.
    None,
    /// The blocks that the encoder writes ([`BLOCKS_PER_FRAME`]).
    Blocks(u32),
    /// The GPU time that the prices of the parts predict, in ms: the fill stops at `aim` (the
    /// target less the margin), inside the reach of each part. A tail with no price of a tail yet
    /// takes the price of a level; a level with no price yet stops at the blocks of the fallback
    /// ([`BLOCKS_PER_FRAME`]; addendum 3, rule 6).
    Time {
        aim: f64,
        prices: clock::Prices,
        reach: clock::Reach,
    },
}

/// An item of a frame's made levels and the blocks that the encoder writes for it: a level of the
/// per-level path, or a tail of a batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Level(u32),
    Tail(u32),
}

impl Item {
    fn blocks(self) -> u32 {
        match self {
            Item::Level(blocks) | Item::Tail(blocks) => blocks,
        }
    }
}

/// The work of a frame so far, as its limit counts it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Spent {
    /// The levels and the tails.
    pub(crate) items: u32,
    /// The encoded blocks of all items, and of the levels of the per-level path.
    pub(crate) blocks: u32,
    pub(crate) level_blocks: u32,
    pub(crate) levels: u32,
    pub(crate) tails: u32,
    /// The predicted time of the items with a price, in ms, and whether an item had none.
    pub(crate) ms: f64,
    pub(crate) unpriced: bool,
}

impl Spent {
    /// The frame's work with `item` added.
    pub(crate) fn with(mut self, limit: Limit, item: Item) -> Spent {
        self.items += 1;
        self.blocks = self.blocks.saturating_add(item.blocks());
        match item {
            Item::Level(blocks) => {
                self.levels += 1;
                self.level_blocks = self.level_blocks.saturating_add(blocks);
            }
            Item::Tail(_) => self.tails += 1,
        }
        match limit.price(item) {
            Some(ms) => self.ms += ms,
            None => self.unpriced = true,
        }
        self
    }

    /// The predicted time of the frame's work: when it stopped at a time and each item had a
    /// price.
    fn predicted(self, limit: Limit) -> Option<f64> {
        (matches!(limit, Limit::Time { .. }) && self.items > 0 && !self.unpriced).then_some(self.ms)
    }
}

impl Limit {
    /// The predicted time of `item` in ms, or [`None`] with no price: a level takes the larger of
    /// its two prices; a tail takes the price of a tail, or before the first reading of the
    /// batches the price of a level (addendum 3, rule 6: a level costs more than a tail, so this
    /// errs on the careful side). A level never takes the price of a tail.
    fn price(self, item: Item) -> Option<f64> {
        let Limit::Time { prices, .. } = self else {
            return None;
        };
        match item {
            Item::Level(blocks) => prices.levels.map(|price| price.of(blocks)),
            Item::Tail(_) => prices.tail.or(prices.levels.map(|price| price.level)),
        }
    }

    /// Whether `item` goes past the limit after the frame's work `spent`. The first item of a
    /// frame always runs: a level or a tail above the limit runs alone in its frame.
    pub(crate) fn over(self, spent: Spent, item: Item) -> bool {
        if spent.items == 0 {
            return false;
        }
        let blocks = spent.blocks.saturating_add(item.blocks());
        match self {
            Limit::None => false,
            Limit::Blocks(most) => blocks > most,
            Limit::Time { aim, prices, reach } => {
                let Some(ms) = self.price(item) else {
                    return match item {
                        // With no price of a level, the fallback counts the frame's level blocks
                        // only: the tails, if they have a price, stop at their time (verdict 1061
                        // N1). The levels of a frame run before its batches, so the two counts
                        // are the same here.
                        Item::Level(own) => spent.level_blocks.saturating_add(own) > BLOCKS_PER_FRAME,
                        // No price of either part: the whole frame stops at the fallback.
                        Item::Tail(_) => blocks > BLOCKS_PER_FRAME,
                    };
                };
                let past_reach = match item {
                    Item::Level(own) => {
                        spent.levels + 1 > reach.levels || spent.level_blocks.saturating_add(own) > reach.blocks
                    }
                    // Tails that take the price of a level have no reach until the first reading
                    // of the batches: that careful price bounds them (addendum 3, rule 5).
                    Item::Tail(_) => prices.tail.is_some() && spent.tails + 1 > reach.tails,
                };
                past_reach || spent.ms + ms > aim
            }
        }
    }
}

/// The time stamps of the made levels ([`clock::GpuClock`]), and why there are none.
#[derive(Default)]
enum Clock {
    /// Not made yet: [`MadeLevels::run`] makes it at the first frame with work.
    #[default]
    Untried,
    On(clock::GpuClock),
    /// The fill stops at the blocks for the session, for the reason given.
    Off(&'static str),
}

/// The cap of a frame's temporaries ([`temporary_bytes`] and the atlases) in a replay, and the
/// most in the live game (the W762 design's A2; verdict 1032, addendum 2). A frame that reaches it
/// starts no more levels or batches, after one at least; the rest goes into the next frame. This
/// acts on both arms; the budget arm stays far under it. The check comes before each item, so the
/// last item of a frame can end above the cap by its own size (a batch's atlas grows inside it).
pub(crate) const TEMPORARY_CAP: u64 = 1 << 30;

/// Where the cap of a frame's temporaries comes from ([`MadeLevels::frame_cap`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CapSource {
    /// [`MadeLevels::fixed_cap`]: a replay (so that its picture does not depend on the free
    /// memory of the device), or a test.
    Fixed,
    /// The budget of the GPU's own memory, less its use, under [`TEMPORARY_CAP`].
    Budget,
    /// [`TEMPORARY_CAP`]: the memory budget less its use is larger, or the device gives no budget.
    #[default]
    Fallback,
}

impl CapSource {
    fn text(self) -> &'static str {
        match self {
            CapSource::Fixed => "fixed",
            CapSource::Budget => "the memory budget less its use",
            CapSource::Fallback => "1 GB, the memory budget less its use is larger or not known",
        }
    }
}

/// The encoder of the blocks: the WGSL of block_compression v0.11.0 (MIT; Nils Hasenbanck and
/// Intel Corporation; its LICENSE beside it), unchanged, from the pinned submodule. The pipelines
/// take it with one change ([`encoder_shader`]).
const ENCODER: &str = include_str!("../../third_party/block_compression/src/shader/bc1_to_5.wgsl");

/// The row of a texel in the encoder's reads of the colour and of the red and green channels:
/// they do not add `uniforms.texture_y_offset`, and only the alpha read of BC2 does
/// (bc1_to_5.wgsl:44, 60, 72 against 86).
const ENCODER_ROW: &str = "let pixel_y = yy * 4u + y;";

/// [`ENCODER`] with the offset in each read of a texel: the tail batch encodes a region of each
/// block format below the one before it in one atlas (`tail::make_tails`), so the rows of a
/// region start at its `texture_y_offset`. Without it, the BC2 and BC3 regions of a batch with
/// BC1 tails encoded the colours of the BC1 rows. The per-level path gives the offset 0.
fn encoder_shader() -> String {
    assert_eq!(ENCODER.matches(ENCODER_ROW).count(), 3);
    ENCODER.replace(ENCODER_ROW, "let pixel_y = yy * 4u + y + uniforms.texture_y_offset;")
}

/// The filter of a texel of a level, by the role of the texture: one text for the per-level path
/// ([`LEVEL`]) and the tail batch (`tail::TAIL`), so that both make the same values.
const FILTER: &str = r"
fn to_linear(c: vec3f) -> vec3f {
    return pow(max(c, vec3f(0.0)), vec3f(2.2));
}
fn to_stored(c: vec3f) -> vec3f {
    return pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.2));
}

// A value as an Rgba16Float texel, rounded toward zero. A store into an Rgba16Float texture
// rounds toward zero on one GPU (an RTX 5070 on Vulkan: the probe of W762) and may round to the
// nearest on another, and pack2x16float rounds as the GPU chooses. So each path rounds here and
// stores an exact value: the per-level path and the tail batch make the same levels on any GPU,
// and on that GPU the same levels as before W762.
fn to_half(x: f32) -> f32 {
    let bits = pack2x16float(vec2f(x, 0.0)) & 0xFFFFu;
    let near = unpack2x16float(bits).x;
    if abs(near) > abs(x) {
        // The next value of a smaller magnitude: sign and magnitude, so one less in the bits.
        return unpack2x16float(bits - 1u).x;
    }
    return near;
}
fn as_half(v: vec4f) -> vec4f {
    return vec4f(to_half(v.x), to_half(v.y), to_half(v.z), to_half(v.w));
}

// One texel of a level from the 2 x 2 texels above it, with the role code of the texture
// (`Role::code`). The values are the stored values, with no bias.
fn filtered(role: u32, a: vec4f, b: vec4f, c: vec4f, d: vec4f) -> vec4f {
    let alpha = (a.a + b.a + c.a + d.a) * 0.25;
    var rgb: vec3f;
    if role == 1u {
        // A normal map: the mean of the normals, normalized again; opposite normals give the
        // normal of a flat surface.
        let n = ((a.rgb + b.rgb + c.rgb + d.rgb) * 0.25) * 2.0 - vec3f(1.0);
        let length_of_n = length(n);
        var unit = vec3f(0.0, 0.0, 1.0);
        if length_of_n > 1e-4 {
            unit = n / length_of_n;
        }
        rgb = unit * 0.5 + vec3f(0.5);
    } else if role == 2u {
        // A spec map: each channel is data, the mean of the stored values.
        rgb = (a.rgb + b.rgb + c.rgb + d.rgb) * 0.25;
    } else {
        // A colour: the mean in linear light.
        rgb = to_stored((to_linear(a.rgb) + to_linear(b.rgb) + to_linear(c.rgb) + to_linear(d.rgb)) * 0.25);
    }
    return vec4f(rgb, alpha);
}
";

/// The per-level path: one level from the one above, and the unpack of [`Storage::Rgba8`]. With
/// [`FILTER`] before it ([`level_shaders`]).
const LEVEL: &str = r"
struct Level {
    source_size: vec2u,
    size: vec2u,
    role: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    // Half a step of the integers that the encoder makes of each channel: the encoder truncates
    // them (bc1_to_5.wgsl, enc_rgb565 and the alpha of BC2 and BC3), so the level holds each value
    // plus this, and the truncation rounds.
    bias: vec4f,
    // The bias of the source: 0 for level 0, the bias of the level above for the others.
    source_bias: vec4f,
}
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var level: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> facts: Level;

fn texel(p: vec2u) -> vec4f {
    return textureLoad(source, min(p, facts.source_size - vec2u(1u)), 0) - facts.source_bias;
}

// One texel of the level from the 2 x 2 texels above it. A texel past the level's own size (the
// level is written at the size of its blocks) repeats its last column or row.
@compute @workgroup_size(8, 8)
fn shrink(@builtin(global_invocation_id) id: vec3u) {
    let written = textureDimensions(level);
    if id.x >= written.x || id.y >= written.y {
        return;
    }
    let p = 2u * min(id.xy, facts.size - vec2u(1u));
    let a = texel(p);
    let b = texel(p + vec2u(1u, 0u));
    let c = texel(p + vec2u(0u, 1u));
    let d = texel(p + vec2u(1u, 1u));
    textureStore(level, id.xy, as_level(filtered(facts.role, a, b, c, d) + facts.bias));
}

// The value that the level stores: an exact Rgba16Float value (`as_half`).
fn as_level(value: vec4f) -> vec4f {
    return as_half(value);
}

// Level 0 of `Storage::Rgba8` from the blocks of the texture: the GPU decodes them.
@compute @workgroup_size(8, 8)
fn unpack(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(level);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    textureStore(level, id.xy, textureLoad(source, id.xy, 0));
}
";

/// The shaders of the per-level path: [`FILTER`] and [`LEVEL`].
fn level_shaders() -> String {
    format!("{FILTER}{LEVEL}")
}

/// [`level_shaders`] with an `Rgba8Unorm` level, for the bump maps ([`Storage::Rgba8`], verdict
/// 1017): the same filter, with no bias; each value stored as it is (the store rounds), and each
/// texel read as it is, as before W762.
fn rgba8_shaders() -> String {
    level_shaders()
        .replace(LEVEL_FORMAT, "texture_storage_2d<rgba8unorm, write>")
        .replace(LEVEL_STORED, "return value;")
}

/// The texts of [`LEVEL`] that the Rgba8 shaders replace: the format of the level and the value
/// that a level stores.
const LEVEL_FORMAT: &str = "texture_storage_2d<rgba16float, write>";
const LEVEL_STORED: &str = "return as_half(value);";

/// The pass that keeps a flat BC1 block opaque.
const OPAQUE: &str = r"
@group(0) @binding(0) var<storage, read_write> blocks: array<u32>;
@group(0) @binding(1) var<uniform> count: vec4u;

// A BC1 block whose two colours are the same value reads as a block of three colours and a
// transparent index 3. The encoder's choice of indices for it is not fixed (its quantizer divides
// by a length of 0), so its indices become 0: the first colour (verdict 1003, F3).
@compute @workgroup_size(64)
fn keep_flat_blocks_opaque(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= count.x {
        return;
    }
    let colours = blocks[2u * id.x];
    if (colours & 0xFFFFu) == (colours >> 16u) {
        blocks[2u * id.x + 1u] = 0u;
    }
}
";

/// What a texture holds: the filter of its levels. From the role bits of its record
/// (`TEXTURE_NORMAL_MAP`, `TEXTURE_SPEC_MAP` of the plugin's link).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    /// A colour: averaged in linear light, the alpha as stored.
    Colour,
    /// A normal map: the normals averaged and normalized again, the height as stored.
    Normal,
    /// A spec map: each channel averaged as stored.
    Spec,
    /// A bump map, from its use in the bump slot of a material (`Renderer::mark_bump`), not from
    /// the record: each channel is data, averaged as stored. Its levels are `Rgba8Unorm`
    /// ([`Storage::Rgba8`]).
    Bump,
}

/// The role bits of the flags word of a texture record.
pub(crate) use crate::stream_records::{TEXTURE_DYNAMIC, TEXTURE_NORMAL_MAP, TEXTURE_SPEC_MAP};

impl Role {
    pub(crate) fn of_flags(flags: u32) -> Role {
        if flags & TEXTURE_NORMAL_MAP != 0 {
            Role::Normal
        } else if flags & TEXTURE_SPEC_MAP != 0 {
            Role::Spec
        } else {
            Role::Colour
        }
    }

    /// The number of the role in the filter's uniform (`facts.role`).
    fn code(self) -> u32 {
        match self {
            Role::Colour => 0,
            Role::Normal => 1,
            Role::Spec | Role::Bump => 2,
        }
    }
}

/// How a texture holds its made levels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Storage {
    /// Blocks of the texture's own format, from the encoder, in the texture of the handle.
    Blocks(Block),
    /// `Rgba8Unorm` texels in a texture of their own: level 0 unpacked from the blocks, each
    /// level below by the filter alone.
    Rgba8,
}

impl Storage {
    /// The storage of the levels of a texture of `block` with the role `role`: `Rgba8` for a bump
    /// map (verdict 1017), blocks for the others.
    pub(crate) fn of(block: Block, role: Role) -> Storage {
        match role {
            Role::Bump => Storage::Rgba8,
            Role::Colour | Role::Normal | Role::Spec => Storage::Blocks(block),
        }
    }
}

/// The block formats that get made levels, with the encoder's entry point of each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Block {
    Bc1,
    Bc2,
    Bc3,
}

impl Block {
    pub(crate) fn of_format(format: wgpu::TextureFormat) -> Option<Block> {
        match format {
            wgpu::TextureFormat::Bc1RgbaUnorm => Some(Block::Bc1),
            wgpu::TextureFormat::Bc2RgbaUnorm => Some(Block::Bc2),
            wgpu::TextureFormat::Bc3RgbaUnorm => Some(Block::Bc3),
            _ => None,
        }
    }

    fn format(self) -> wgpu::TextureFormat {
        match self {
            Block::Bc1 => wgpu::TextureFormat::Bc1RgbaUnorm,
            Block::Bc2 => wgpu::TextureFormat::Bc2RgbaUnorm,
            Block::Bc3 => wgpu::TextureFormat::Bc3RgbaUnorm,
        }
    }

    /// The bytes of one block, from wgpu.
    pub(crate) fn bytes(self) -> u32 {
        self.format().block_copy_size(None).expect("a block format has a block size")
    }

    fn entry_point(self) -> &'static str {
        match self {
            Block::Bc1 => "compress_bc1",
            Block::Bc2 => "compress_bc2",
            Block::Bc3 => "compress_bc3",
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// Half a step of the integers that the encoder makes of each channel (red, green, blue,
    /// alpha): 0 to 255, and 0 to 15 for the alpha of BC2. The encoder truncates them, so the
    /// filter adds this, and the truncation rounds ([`LEVEL`], `bias`).
    pub(crate) fn bias(self) -> [f32; 4] {
        let byte = 0.5 / 255.0;
        match self {
            Block::Bc2 => [byte, byte, byte, 0.5 / 15.0],
            Block::Bc1 | Block::Bc3 => [byte; 4],
        }
    }
}

/// The number of levels of a full chain down to 1 x 1.
pub(crate) fn full_levels(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

/// The side of level `level` of a side `side` of level 0.
pub(crate) fn level_side(side: u32, level: u32) -> u32 {
    (side >> level).max(1)
}

/// The side of the blocks that hold a side of `side` texels: a multiple of 4 (verdict 1003, F2).
pub(crate) fn physical(side: u32) -> u32 {
    side.max(1).div_ceil(4) * 4
}

/// The blocks of level `level` of a texture of `width` x `height`.
pub(crate) fn level_blocks(width: u32, height: u32, level: u32) -> u32 {
    (physical(level_side(width, level)) / 4) * (physical(level_side(height, level)) / 4)
}

/// The blocks that the encoder writes for level `level` of a `width` x `height` texture of
/// `block`: the level's rows of blocks at the encoded width of [`level_layout`]. The charge of a
/// level (W762 design 4.3): a small level is encoded wider than its own blocks, and the encoder
/// does that work.
pub(crate) fn encoded_blocks(width: u32, height: u32, level: u32, block: Block) -> u32 {
    let physical_height = physical(level_side(height, level));
    let layout = level_layout(physical(level_side(width, level)), physical_height, block.bytes());
    layout.encoded_width / 4 * (physical_height / 4)
}

/// Whether a texture of this record gets made levels: one level, both sides 8 or more, a block
/// format that the GPU takes as it is (not decoded to pixels), and not a texture that the game
/// writes again (`TEXTURE_DYNAMIC`). A BC1 texture with a transparent texel (a cut-out) needs
/// [`has_cutout`] too: the encoder writes no transparent texel.
pub(crate) fn wanted(levels: u32, width: u32, height: u32, format: wgpu::TextureFormat, flags: u32, decoded: bool) -> bool {
    levels == 1
        && width >= 8
        && height >= 8
        && !decoded
        && flags & TEXTURE_DYNAMIC == 0
        && Block::of_format(format).is_some()
}

/// Whether the BC1 blocks `bc1` have a transparent texel: a block of three colours (its first
/// colour not above its second, as u16) that uses index 3 (verdict 1003, F3).
pub(crate) fn has_cutout(bc1: &[u8]) -> bool {
    let (blocks, _) = bc1.as_chunks::<8>();
    blocks.iter().any(|block| {
        let first = u16::from_le_bytes([block[0], block[1]]);
        let second = u16::from_le_bytes([block[2], block[3]]);
        if first > second {
            return false;
        }
        let indexes = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
        (0..16).any(|texel| (indexes >> (2 * texel)) & 3 == 3)
    })
}

/// How the encoder writes a level's blocks into its buffer, for one copy of the whole level: the
/// width in texels that the encoder encodes, and the bytes of a row of blocks in the buffer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct LevelLayout {
    pub(crate) encoded_width: u32,
    pub(crate) bytes_per_row: Option<u32>,
}

/// The layout of a level of `width` x `height` texels (its physical size, multiples of 4) with
/// blocks of `block_bytes`. A copy of 2 or more rows of blocks needs a row of a multiple of 256
/// bytes (wgpu's COPY_BYTES_PER_ROW_ALIGNMENT; verdict 1003, F1). So the encoder encodes a width
/// whose row of blocks has that size, and the copy takes only the level's own width of each row.
/// One copy for each row of blocks was a fixed cost of each row that the budget did not see
/// (W755, item 4). A level of one row of blocks needs no row length.
pub(crate) fn level_layout(width: u32, height: u32, block_bytes: u32) -> LevelLayout {
    if height / 4 == 1 {
        return LevelLayout {
            encoded_width: width,
            bytes_per_row: None,
        };
    }
    let row = (width / 4 * block_bytes).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    LevelLayout {
        encoded_width: row / block_bytes * 4,
        bytes_per_row: Some(row),
    }
}

/// The filter of [`FILTER`] on the CPU, for the tests: the texel of a level from its
/// 2 x 2 texels above, as stored values 0..1.
#[cfg(test)]
pub(crate) fn shrink_texel(role: Role, texels: [[f32; 4]; 4]) -> [f32; 4] {
    let mean = |channel: usize, f: &dyn Fn(f32) -> f32| texels.iter().map(|t| f(t[channel])).sum::<f32>() * 0.25;
    let alpha = mean(3, &|v| v);
    match role {
        Role::Normal => {
            let n: Vec<f32> = (0..3).map(|c| mean(c, &|v| v) * 2.0 - 1.0).collect();
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let unit = if length > 1e-4 {
                [n[0] / length, n[1] / length, n[2] / length]
            } else {
                [0.0, 0.0, 1.0]
            };
            [unit[0] * 0.5 + 0.5, unit[1] * 0.5 + 0.5, unit[2] * 0.5 + 0.5, alpha]
        }
        Role::Spec | Role::Bump => [mean(0, &|v| v), mean(1, &|v| v), mean(2, &|v| v), alpha],
        Role::Colour => {
            let linear = |v: f32| v.max(0.0).powf(2.2);
            let stored = |v: f32| v.max(0.0).powf(1.0 / 2.2);
            [
                stored(mean(0, &linear)),
                stored(mean(1, &linear)),
                stored(mean(2, &linear)),
                alpha,
            ]
        }
    }
}

/// The pipelines of the made levels: a live session makes them on a thread
/// ([`MadeLevels::start_pipelines`]), a replay at its first job.
struct Pipelines {
    shrink: wgpu::ComputePipeline,
    encoders: [wgpu::ComputePipeline; 3],
    opaque: wgpu::ComputePipeline,
    /// The filter and the unpack of [`Storage::Rgba8`].
    shrink_rgba8: wgpu::ComputePipeline,
    unpack: wgpu::ComputePipeline,
    /// The kernel of the tail batch (`tail`).
    tail: wgpu::ComputePipeline,
}

/// The WGSL texts of [`Pipelines`] (a test changes some).
struct Shaders {
    level: String,
    rgba8: String,
    tail: String,
    encoder: String,
}

impl Pipelines {
    fn new(device: &wgpu::Device, shaders: Shaders) -> Pipelines {
        let ours = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("made levels"),
            source: wgpu::ShaderSource::Wgsl(shaders.level.into()),
        });
        let opaque = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("made levels, flat blocks"),
            source: wgpu::ShaderSource::Wgsl(OPAQUE.into()),
        });
        let encoder = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("made levels, the block encoder"),
            source: wgpu::ShaderSource::Wgsl(shaders.encoder.into()),
        });
        let rgba8 = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("made levels, Rgba8"),
            source: wgpu::ShaderSource::Wgsl(shaders.rgba8.into()),
        });
        let tails = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("made levels, the tails"),
            source: wgpu::ShaderSource::Wgsl(shaders.tail.into()),
        });
        let pipeline = |module: &wgpu::ShaderModule, entry: &str| {
            device.counted_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Pipelines {
            shrink: pipeline(&ours, "shrink"),
            encoders: [Block::Bc1, Block::Bc2, Block::Bc3].map(|block| pipeline(&encoder, block.entry_point())),
            opaque: pipeline(&opaque, "keep_flat_blocks_opaque"),
            shrink_rgba8: pipeline(&rgba8, "shrink"),
            unpack: pipeline(&rgba8, "unpack"),
            tail: pipeline(&tails, "make_tails"),
        }
    }
}

/// A texture whose levels are being made.
struct Job {
    handle: u32,
    /// The texture of the handle: its level 0 is the source of the levels.
    held: wgpu::Texture,
    /// The texture whose levels are made: `held` for blocks, a texture of its own for `Rgba8`.
    texture: wgpu::Texture,
    storage: Storage,
    role: Role,
    /// The next level to make: from 1 for blocks, from 0 (the unpack) for `Rgba8`.
    next: u32,
    /// Blocks only: the level above `next` as `Rgba16Float`, or None for level 1 (it reads level
    /// 0 of the texture itself: the GPU decodes its blocks).
    above: Option<wgpu::Texture>,
    /// The frame of the queue, for the count of frames until the swap.
    queued_at: u32,
}

/// The texture of a job and what decides its levels: the texture has all its levels, with level 0
/// written. Kept as it is while the job waits for its first use ([`MadeLevels::used`], the W762
/// design 4.8).
pub(crate) struct Source {
    pub(crate) held: wgpu::Texture,
    pub(crate) block: Block,
    pub(crate) role: Role,
}

/// What the batches of the tails of one frame use and give ([`MadeLevels::run_batches`]).
struct Batches<'a> {
    device: &'a wgpu::Device,
    encoder: &'a mut wgpu::CommandEncoder,
    pipelines: &'a Pipelines,
    frame: u32,
    limit: Limit,
    work: FrameCounts,
    /// The frame's work as its limit counts it ([`Limit::over`]).
    spent: Spent,
    done: Vec<Done>,
    /// The bytes of the frame's per-level temporaries, the frame's cap ([`TEMPORARY_CAP`]), and
    /// whether the frame stopped at it.
    temporaries: u64,
    cap: u64,
    capped: bool,
}

/// A texture whose levels are all made ([`MadeLevels::run`]).
pub(crate) struct Done {
    pub(crate) handle: u32,
    /// The texture of the handle at the queue: the swap is only for a handle that still holds it.
    pub(crate) held: wgpu::Texture,
    /// The texture with all the levels: `held`, or the `Rgba8Unorm` texture of [`Storage::Rgba8`].
    pub(crate) levels: wgpu::Texture,
}

/// The work of one frame's made levels (the W762 design, test M0). [`Counts::frame_most`] keeps
/// the most of each count over the frames, each count on its own.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameCounts {
    /// The levels made.
    pub(crate) levels: u32,
    /// The items: the levels of the per-level path and the tails of the batches.
    pub(crate) units: u32,
    /// The compute passes, their dispatches, and the copies into the textures.
    pub(crate) passes: u32,
    pub(crate) dispatches: u32,
    pub(crate) copies: u32,
    /// The charge of the frame against the budget: the blocks that the encoder writes
    /// ([`encoded_blocks`]), and [`level_blocks`] for the levels of `Rgba8`.
    pub(crate) charged: u32,
    /// The blocks of the levels themselves ([`level_blocks`]): the charge before W762.
    pub(crate) level_blocks: u32,
    /// The textures whose tails a batch made, and the batches (`tail`).
    pub(crate) tail_textures: u32,
    pub(crate) batches: u32,
}

impl FrameCounts {
    fn most(self, other: FrameCounts) -> FrameCounts {
        FrameCounts {
            levels: self.levels.max(other.levels),
            units: self.units.max(other.units),
            passes: self.passes.max(other.passes),
            dispatches: self.dispatches.max(other.dispatches),
            copies: self.copies.max(other.copies),
            charged: self.charged.max(other.charged),
            level_blocks: self.level_blocks.max(other.level_blocks),
            tail_textures: self.tail_textures.max(other.tail_textures),
            batches: self.batches.max(other.batches),
        }
    }
}

/// The counts of the report ([`MadeLevels::report_line`]).
#[derive(Default, Debug)]
pub(crate) struct Counts {
    pub(crate) queued: u32,
    pub(crate) done: u32,
    pub(crate) dropped: u32,
    pub(crate) skipped_cutout: u32,
    pub(crate) blocks: u64,
    pub(crate) blocks_most: u32,
    pub(crate) frames_most: u32,
    pub(crate) swapped: u32,
    pub(crate) bytes: u64,
    /// The most bytes of temporaries ([`temporary_bytes`], and the atlases of the tail batches)
    /// that one frame's encoder holds until its submit (verdict 1013, C1: a drained frame makes
    /// all the queued levels).
    pub(crate) temporary_most: u64,
    /// The bytes that the queue holds after a frame's work ([`MadeLevels::held_bytes`]): the most,
    /// and the value after the last frame (verdict 1032, C2).
    pub(crate) held_most: u64,
    pub(crate) held_last: u64,
    /// The cap of the temporaries of the last frame with work, its source, and the frames that
    /// stopped at it ([`TEMPORARY_CAP`]).
    pub(crate) cap: u64,
    pub(crate) cap_source: CapSource,
    pub(crate) capped_frames: u32,
    /// The jobs of [`Storage::Rgba8`], and the bytes of their textures (all levels).
    pub(crate) rgba8: u32,
    pub(crate) rgba8_bytes: u64,
    /// The textures with made levels that a mark of a bump map made again (`Renderer::mark_bump`).
    pub(crate) remade_as_bump: u32,
    /// The most of each count of one frame's work.
    pub(crate) frame_most: FrameCounts,
    /// The sum of [`FrameCounts::level_blocks`] over the frames ([`Counts::blocks`] is the sum of
    /// the charges).
    pub(crate) level_blocks: u64,
    /// The textures that waited for their first use ([`MadeLevels::at_use`]), and the jobs that
    /// a first use started.
    pub(crate) unused: u32,
    pub(crate) first_uses: u32,
    /// The frame of the last swap: the end of the made levels of a load (the W762 condition C3).
    pub(crate) last_done: u32,
    /// The readings of the GPU time ([`clock::GpuClock`]), the bad ones (an end before its begin,
    /// or 0, of a part with work), the readings of each part (the per-level part, the batches),
    /// and the most frames from a frame to its reading.
    pub(crate) readings: u32,
    pub(crate) bad_readings: u32,
    pub(crate) part_readings: [u32; 2],
    pub(crate) delay_most: u32,
    /// The readings of the frames that stopped at a time ([`Limit::Time`]): all of them, those
    /// above the target, and those above 1.5 times the target (the W770 design, M4).
    pub(crate) timed: u32,
    pub(crate) above_target: u32,
    pub(crate) above_half_again: u32,
    /// The most GPU time of a frame's made levels that a reading gave, in ms.
    pub(crate) measured_most: f64,
    /// The one-level textures that are not dynamic, by [`census_bin`] and by kind ([`Block::index`],
    /// [`CENSUS_DECODED`], [`CENSUS_OTHER`]): the census of the W762 measurement M3.
    pub(crate) census: [[u32; 5]; 4],
}

/// A kind of the census ([`Counts::census`]): a block texture that the CPU decodes (a side that
/// is not a multiple of 4), and a texture of another format.
pub(crate) const CENSUS_DECODED: usize = 3;
pub(crate) const CENSUS_OTHER: usize = 4;

/// The bin of a texture's larger side in the census ([`Counts::census`]): 16 or less, 32 or less,
/// 64 or less, larger.
pub(crate) fn census_bin(width: u32, height: u32) -> usize {
    match width.max(height) {
        0..=16 => 0,
        17..=32 => 1,
        33..=64 => 2,
        _ => 3,
    }
}

/// The queue of the textures whose levels are made, and its pipelines.
#[derive(Default)]
pub(crate) struct MadeLevels {
    jobs: VecDeque<Job>,
    /// The block jobs whose next level is the first of their tail: they wait for a batch
    /// (`tail`), in the order of the queue.
    tails: VecDeque<Job>,
    /// The atlases of the batches, while jobs wait.
    tail_atlas: Option<tail::TailAtlas>,
    /// The textures whose job waits for their first use, by handle.
    unused: FxHashMap<u32, Source>,
    /// A loaded texture's job waits for its first use in a draw that reads its levels
    /// ([`MadeLevels::used`]; the W762 design 4.8): a texture that only the UI draws, or only a
    /// stage that reads level 0, gets no levels made. Off only in the tests whose jobs start at
    /// the load, as before W762.
    pub(crate) at_use: bool,
    /// Each level on the per-level path, no tail batch: the tests that compare the two paths.
    pub(crate) per_level_only: bool,
    /// The tail batch with no rounding to `Rgba16Float` between its levels: the null of the GPU
    /// test of the rounding.
    #[cfg(test)]
    pub(crate) tail_without_rounding: bool,
    /// The per-level path with no rounding in the shader: the store rounds, as before W762.
    #[cfg(test)]
    pub(crate) level_without_rounding: bool,
    /// The encoder as the submodule has it, with no offset in its reads of the colour: the null
    /// of the GPU test of a batch of all block formats.
    #[cfg(test)]
    pub(crate) encoder_without_offset: bool,
    pipelines: Option<Pipelines>,
    /// The thread that makes the pipelines, until it gives them ([`MadeLevels::start_pipelines`]).
    making: Option<mpsc::Receiver<Pipelines>>,
    pub(crate) counts: Counts,
    /// Each frame makes all the queued levels, with no budget: set for a replay (`cli.rs`), so
    /// that a replay's picture does not depend on the frames since a texture's load. The dual
    /// tour of the replay gate compares mode gpu at frame 2 of a stop with mode off at frame 4,
    /// and a texture that loads at the stop swapped between them (W755, the gate of 208ed37). The
    /// live game keeps the budget of [`BLOCKS_PER_FRAME`]. The measuring switch
    /// `MGE_XE_MADE_LEVELS` sets it in both (`all`) or in neither (`budget`): the arms "all at
    /// once" and "budget" of W762.
    pub(crate) drain: bool,
    /// A fixed cap of a frame's temporaries: [`TEMPORARY_CAP`] in a replay (`cli.rs`), a lower
    /// one in a test. [`None`] in the live game: the cap comes from the device
    /// ([`MadeLevels::frame_cap`]).
    pub(crate) fixed_cap: Option<u64>,
    /// The time stamps of the frames with work, the prices that their readings give, and the
    /// GPU time of a frame where the fill stops, in ms (W770).
    clock: Clock,
    model: clock::CostModel,
    pub(crate) target_ms: f64,
    /// The bad readings since the last good one ([`clock::BAD_IN_A_ROW`]).
    bad_in_a_row: u32,
}

impl MadeLevels {
    /// An empty queue whose jobs wait for their first use; `drain` from `MGE_XE_MADE_LEVELS=all`
    /// (a replay sets it again, `cli.rs`), and the GPU time of a frame where the fill stops.
    /// The tests keep the block budget: the time of a frame differs from run to run
    /// (the test method `time_the_work` turns the time budget on).
    pub(crate) fn new(drain: bool, target_ms: f64) -> MadeLevels {
        MadeLevels {
            drain,
            at_use: true,
            target_ms,
            clock: if cfg!(test) { Clock::Off("a test") } else { Clock::Untried },
            ..Default::default()
        }
    }

    /// The time of a frame's made levels from the extension's setting
    /// (`ExtensionSettings::made_levels_ms`): above 0 the target of the time budget; 0 (or less) the
    /// fixed budget of blocks for the session.
    pub(crate) fn take_setting(&mut self, ms: f64) {
        if ms > 0.0 {
            self.target_ms = ms;
        } else {
            self.clock = Clock::Off("the setting");
        }
    }

    /// The time budget in a test: the clock is made at the next frame with work, as in the game.
    #[cfg(test)]
    pub(crate) fn time_the_work(&mut self) {
        self.clock = Clock::Untried;
    }

    /// The cap of this frame's temporaries and its source: the fixed cap, else the lower of
    /// [`TEMPORARY_CAP`] and the memory budget less its use. Read once in a frame with work.
    fn frame_cap(&self, device: &wgpu::Device) -> (u64, CapSource) {
        if let Some(cap) = self.fixed_cap {
            return (cap, CapSource::Fixed);
        }
        match crate::gpu::memory_budget(device) {
            Some((budget, used)) if budget.saturating_sub(used) < TEMPORARY_CAP => {
                (budget.saturating_sub(used), CapSource::Budget)
            }
            _ => (TEMPORARY_CAP, CapSource::Fallback),
        }
    }

    /// The stop of [`MadeLevels::run`], for the report lines: the time, the blocks and why, or
    /// "all at once".
    fn arm(&self) -> String {
        match &self.clock {
            _ if self.drain => "all at once".to_owned(),
            Clock::Off(reason) => format!("blocks {BLOCKS_PER_FRAME} ({reason})"),
            Clock::Untried | Clock::On(_) => format!("time {:.2} ms", self.target_ms),
        }
    }

    /// Where this frame's fill stops: with the time stamps, the time less the margin, inside the
    /// reach of each part (before the first reading of the per-level part, its levels stop at
    /// the blocks); else the blocks.
    fn limit(&self) -> Limit {
        if self.drain {
            return Limit::None;
        }
        match &self.clock {
            Clock::On(_) => Limit::Time {
                aim: self.target_ms - self.model.margin(),
                prices: self.model.prices(),
                reach: self.model.reach(BLOCKS_PER_FRAME),
            },
            Clock::Untried | Clock::Off(_) => Limit::Blocks(BLOCKS_PER_FRAME),
        }
    }

    /// The time stamps at the first frame with work: on, or off with the reason.
    fn make_clock(&mut self, device: &wgpu::Device, queue: &crate::queue::Queue) {
        if matches!(self.clock, Clock::Untried) {
            self.clock = match clock::GpuClock::new(device, queue) {
                Some(clock) => Clock::On(clock),
                None => Clock::Off("no time stamps in an encoder"),
            };
        }
    }

    /// The readings that have arrived, into the model and the counts. A bad reading is skipped;
    /// after [`clock::BAD_IN_A_ROW`] in a row the session stops at the blocks.
    fn take_readings(&mut self, device: &wgpu::Device, frame: u32) {
        let readings = match &mut self.clock {
            Clock::On(clock) => clock.arrived(device),
            Clock::Untried | Clock::Off(_) => return,
        };
        for (pending, times) in readings {
            self.take_reading(frame, pending, times);
        }
    }

    /// One reading of the frame of `pending`, at `frame`: the GPU times of its two parts in ms.
    /// A part with work and no time makes it a bad reading; a part with no work gives no reading
    /// of its price.
    fn take_reading(&mut self, frame: u32, pending: clock::Pending, times: clock::PartTimes) {
        let c = &mut self.counts;
        c.delay_most = c.delay_most.max(frame.saturating_sub(pending.frame));
        let worked = [pending.levels > 0, pending.tails > 0];
        if worked.iter().zip(times).any(|(&worked, time)| worked && time.is_none()) {
            c.bad_readings += 1;
            self.bad_in_a_row += 1;
            if self.bad_in_a_row == clock::BAD_IN_A_ROW {
                self.clock = Clock::Off("8 bad readings in a row");
            }
            return;
        }
        self.bad_in_a_row = 0;
        // The times of the parts with work only.
        let parts: clock::PartTimes = [0, 1].map(|part| times[part].filter(|_| worked[part]));
        let ms: f64 = parts.iter().flatten().sum();
        c.readings += 1;
        c.measured_most = c.measured_most.max(ms);
        if let Some(level_ms) = parts[0] {
            c.part_readings[0] += 1;
            self.model.add_levels(pending.levels, pending.blocks, level_ms);
        }
        if let Some(tail_ms) = parts[1] {
            c.part_readings[1] += 1;
            self.model.add_tails(pending.tails, tail_ms);
        }
        if let Some(predicted) = pending.predicted {
            c.timed += 1;
            c.above_target += u32::from(ms > self.target_ms);
            c.above_half_again += u32::from(ms > 1.5 * self.target_ms);
            self.model.add_error(ms - predicted);
        }
    }

    /// After the submit of the frame's encoder: the map of its time stamps.
    pub(crate) fn after_submit(&mut self) {
        if let Clock::On(clock) = &mut self.clock {
            clock.after_submit();
        }
    }

    /// Queues the texture of `handle` for its levels, in the storage of its role
    /// ([`Storage::of`]). With [`MadeLevels::at_use`], the job of a texture with no use yet
    /// (`new_unused`: a new load), or whose job still waited for its first use, waits for that use
    /// ([`MadeLevels::used`]); the job of a texture that a draw used starts at once.
    pub(crate) fn queue(&mut self, device: &wgpu::Device, handle: u32, source: Source, frame: u32, new_unused: bool) {
        let waits_for_use = self.at_use && (new_unused || self.unused.contains_key(&handle));
        self.forget(handle);
        if waits_for_use {
            self.counts.unused += 1;
            self.unused.insert(handle, source);
            return;
        }
        self.start(device, handle, source, frame);
    }

    /// The first use of the texture of `handle` in a draw that reads its levels: its job, if it
    /// waits for the use, starts in the queue.
    pub(crate) fn used(&mut self, device: &wgpu::Device, handle: u32, frame: u32) {
        if let Some(source) = self.unused.remove(&handle) {
            self.counts.first_uses += 1;
            self.start(device, handle, source, frame);
        }
    }

    /// Whether a job waits for its first use: [`MadeLevels::used`] has work only then.
    pub(crate) fn waits_for_uses(&self) -> bool {
        !self.unused.is_empty()
    }

    /// Puts the job of `held` into the queue.
    fn start(&mut self, device: &wgpu::Device, handle: u32, source: Source, frame: u32) {
        let Source { held, block, role } = source;
        self.counts.queued += 1;
        let (width, height, levels) = (held.width(), held.height(), held.mip_level_count());
        let storage = Storage::of(block, role);
        let (texture, next) = match storage {
            Storage::Blocks(block) => {
                self.counts.bytes += (1..levels)
                    .map(|level| u64::from(level_blocks(width, height, level) * block.bytes()))
                    .sum::<u64>();
                (held.clone(), 1)
            }
            Storage::Rgba8 => {
                self.counts.rgba8 += 1;
                self.counts.rgba8_bytes += (0..levels)
                    .map(|level| u64::from(level_side(width, level)) * u64::from(level_side(height, level)) * 4)
                    .sum::<u64>();
                (rgba8_texture(device, width, height, levels), 0)
            }
        };
        self.jobs.push_back(Job {
            handle,
            held,
            texture,
            storage,
            role,
            next,
            above: None,
            queued_at: frame,
        });
    }

    /// The job of `handle` goes: its texture was freed, made again or written again. A job that
    /// waited for its first use goes with no count: no work was done for it.
    pub(crate) fn forget(&mut self, handle: u32) {
        self.unused.remove(&handle);
        let before = self.jobs.len() + self.tails.len();
        self.jobs.retain(|job| job.handle != handle);
        self.tails.retain(|job| job.handle != handle);
        self.counts.dropped += (before - self.jobs.len() - self.tails.len()) as u32;
    }

    /// Whether a job of `handle` is in the queue.
    #[cfg(test)]
    pub(crate) fn waits(&self, handle: u32) -> bool {
        self.jobs.iter().chain(&self.tails).any(|job| job.handle == handle)
    }

    /// Whether the job of `handle` waits for its first use.
    #[cfg(test)]
    pub(crate) fn waits_for_use(&self, handle: u32) -> bool {
        self.unused.contains_key(&handle)
    }

    /// The shaders of the pipelines.
    fn shaders(&self) -> Shaders {
        // The tests change some texts.
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut shaders = Shaders {
            level: level_shaders(),
            rgba8: rgba8_shaders(),
            tail: tail::tail_shaders(),
            encoder: encoder_shader(),
        };
        #[cfg(test)]
        {
            if self.encoder_without_offset {
                shaders.encoder = ENCODER.to_string();
            }
            if self.level_without_rounding {
                shaders.level = shaders.level.replace(LEVEL_STORED, "return value;");
            }
            if self.tail_without_rounding {
                shaders.tail = tail::tail_shaders_without_rounding();
            }
        }
        shaders
    }

    /// Makes the pipelines on a thread, for a live session. On DirectX 12 their compile takes
    /// about 200 ms, and on the frame's thread that is a hitch at the first job. Until the thread
    /// gives them, the jobs wait and their textures draw with level 0.
    pub(crate) fn start_pipelines(&mut self, device: &wgpu::Device) {
        if self.pipelines.is_some() || self.making.is_some() {
            return;
        }
        let (sender, making) = mpsc::channel();
        let (device, shaders) = (device.clone(), self.shaders());
        let spawned = std::thread::Builder::new()
            .name("made level pipelines".into())
            .spawn(move || {
                let started = std::time::Instant::now();
                let pipelines = Pipelines::new(&device, shaders);
                println!(
                    "made mip levels: the pipelines are made on a thread in {:.0} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
                // The session can end before the pipelines are made.
                let _ = sender.send(pipelines);
            });
        match spawned {
            Ok(_) => self.making = Some(making),
            Err(error) => println!("made mip levels: no thread for the pipelines ({error}); the first job makes them"),
        }
    }

    /// The pipelines, or [`None`] while the thread makes them. With no thread, or when the thread
    /// ended without them, this call makes them.
    fn take_pipelines(&mut self, device: &wgpu::Device) -> Option<Pipelines> {
        if let Some(pipelines) = self.pipelines.take() {
            return Some(pipelines);
        }
        if let Some(making) = &self.making {
            match making.try_recv() {
                Ok(pipelines) => {
                    self.making = None;
                    return Some(pipelines);
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => self.making = None,
            }
        }
        let _long = crate::LongStep::begin();
        Some(Pipelines::new(device, self.shaders()))
    }

    /// A job whose levels are all made goes to `done`.
    fn finish(&mut self, job: Job, frame: u32, done: &mut Vec<Done>) {
        self.counts.done += 1;
        self.counts.last_done = frame;
        self.counts.frames_most = self.counts.frames_most.max(frame.saturating_sub(job.queued_at));
        done.push(Done {
            handle: job.handle,
            held: job.held,
            levels: job.texture,
        });
    }

    /// Whether `job`'s next level is the first of its tail, for a batch: a block job, with the
    /// tail batch on.
    fn at_tail(&self, job: &Job) -> bool {
        matches!(job.storage, Storage::Blocks(_))
            && !self.per_level_only
            && job.next == tail::tail_start(job.texture.width(), job.texture.height())
    }

    /// Makes levels within the frame's budget ([`MadeLevels::limit`]; all of them with
    /// [`MadeLevels::drain`]) into `encoder`, and gives the textures whose levels are all made, for
    /// the swap of their views. First the large levels of the front jobs, one at a time; a job
    /// whose next level is the first of its tail waits for a batch. Then the batches of the waiting
    /// tails, in the order of the queue, with what the budget leaves: one batch, or with the drain
    /// as many as it takes until no tail waits (verdict 1014, C1). A pair of time stamps goes
    /// around each part, and the readings of earlier frames go into the prices first.
    pub(crate) fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &crate::queue::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: u32,
    ) -> Vec<Done> {
        self.take_readings(device, frame);
        let mut done = Vec::new();
        if self.jobs.is_empty() && self.tails.is_empty() {
            self.tail_atlas = None;
            self.counts.held_last = 0;
            return done;
        }
        let Some(pipelines) = self.take_pipelines(device) else {
            return done;
        };
        self.make_clock(device, queue);
        let limit = self.limit();
        if let Clock::On(clock) = &mut self.clock {
            clock.begin(encoder);
        }
        let mut work = FrameCounts::default();
        let mut spent = Spent::default();
        let mut temporaries = 0u64;
        let (cap, source) = self.frame_cap(device);
        (self.counts.cap, self.counts.cap_source) = (cap, source);
        // The atlases kept from the frames before are in the frame's memory too.
        let kept = self.atlas_bytes();
        let mut capped = false;
        while let Some(job) = self.jobs.front() {
            if self.at_tail(job) {
                let job = self.jobs.pop_front().expect("the front job");
                self.tails.push_back(job);
                continue;
            }
            let job = self.jobs.front_mut().expect("the front job");
            let (width, height) = (job.texture.width(), job.texture.height());
            let own_blocks = level_blocks(width, height, job.next);
            let charge = match job.storage {
                Storage::Blocks(block) => encoded_blocks(width, height, job.next, block),
                Storage::Rgba8 => own_blocks,
            };
            let item = Item::Level(charge);
            if limit.over(spent, item) {
                break;
            }
            let bytes = match job.storage {
                Storage::Blocks(block) => temporary_bytes(width, height, job.next, block),
                Storage::Rgba8 => 0,
            };
            if work.levels > 0 && kept + temporaries + bytes > cap {
                capped = true;
                break;
            }
            match job.storage {
                Storage::Blocks(block) => {
                    temporaries += bytes;
                    make_level(device, encoder, &pipelines, job, block, &mut work);
                }
                Storage::Rgba8 => make_rgba8_level(device, encoder, &pipelines, job, &mut work),
            }
            work.levels += 1;
            work.units += 1;
            work.charged = work.charged.saturating_add(charge);
            work.level_blocks = work.level_blocks.saturating_add(own_blocks);
            spent = spent.with(limit, item);
            if job.next >= job.texture.mip_level_count() {
                let job = self.jobs.pop_front().expect("the front job");
                self.finish(job, frame, &mut done);
            }
        }
        if let Clock::On(clock) = &mut self.clock {
            clock.split(encoder);
        }

        let mut now = Batches {
            device,
            encoder,
            pipelines: &pipelines,
            frame,
            limit,
            work,
            spent,
            done,
            temporaries,
            cap,
            capped,
        };
        self.run_batches(&mut now);
        let Batches {
            encoder,
            work,
            spent,
            done,
            capped,
            ..
        } = now;
        if let Clock::On(clock) = &mut self.clock {
            let pending = clock::Pending {
                frame,
                levels: spent.levels,
                blocks: spent.level_blocks,
                tails: spent.tails,
                predicted: spent.predicted(limit),
            };
            clock.end(encoder, pending);
        }
        self.counts.capped_frames += u32::from(capped);
        self.pipelines = Some(pipelines);
        self.counts.blocks += u64::from(work.charged);
        self.counts.blocks_most = self.counts.blocks_most.max(work.charged);
        self.counts.level_blocks += u64::from(work.level_blocks);
        self.counts.frame_most = self.counts.frame_most.most(work);
        // The atlas that this frame's batches used stays until the queue is empty, so it is a
        // temporary of this frame and held bytes after it.
        let atlases = self.atlas_bytes();
        self.counts.temporary_most = self.counts.temporary_most.max(temporaries + atlases);
        let held = self.held_bytes();
        self.counts.held_most = self.counts.held_most.max(held);
        self.counts.held_last = held;
        done
    }

    /// The bytes of the atlas of the tail batches, kept while tails wait.
    fn atlas_bytes(&self) -> u64 {
        self.tail_atlas.as_ref().map_or(0, tail::TailAtlas::bytes)
    }

    /// The bytes of the temporaries that the queue holds from one frame to the next: the level
    /// above of each job of the per-level path, and the atlas. The textures of the jobs are not
    /// counted: each one becomes the texture of its handle.
    pub(crate) fn held_bytes(&self) -> u64 {
        let above: u64 = self
            .jobs
            .iter()
            .chain(&self.tails)
            .filter_map(|job| job.above.as_ref())
            .map(texture_bytes)
            .sum();
        above + self.atlas_bytes()
    }

    /// The batches of the waiting tails, in the order of their queue: one batch with what the
    /// budget leaves, or with the drain as many as it takes until none waits.
    fn run_batches(&mut self, now: &mut Batches) {
        let mut queue = std::mem::take(&mut self.tails);
        let mut atlas = self.tail_atlas.take();
        let limits = now.device.limits();
        while !queue.is_empty() {
            // The cap of the frame's temporaries: the levels and the atlas (taken out). One item
            // at least in each frame.
            let made = now.work.levels > 0 || now.work.batches > 0;
            let bytes = now.temporaries + atlas.as_ref().map_or(0, tail::TailAtlas::bytes);
            if now.capped || (made && bytes >= now.cap) {
                now.capped = true;
                break;
            }
            let waiting: Vec<tail::TailJob> = queue
                .iter()
                .map(|job| match job.storage {
                    Storage::Blocks(block) => tail::TailJob::of(job, block),
                    Storage::Rgba8 => unreachable!("only block jobs wait for a tail"),
                })
                .collect();
            let layout = tail::batch_layout(
                waiting.iter().copied(),
                tail::BatchLimits {
                    spent: now.spent,
                    limit: now.limit,
                    rows: limits.max_texture_dimension_2d,
                    scratch_elements: (limits.max_storage_buffer_binding_size / 16).min(u64::from(u32::MAX)) as u32,
                },
            );
            let taken = layout.places.len();
            if taken == 0 {
                break;
            }
            let tails: Vec<(tail::TailJob, u32)> = waiting[..taken]
                .iter()
                .zip(&queue)
                .map(|(tail, job)| (*tail, job.role.code()))
                .collect();
            let batch = tail::Batch { tails, layout };
            tail::make_tails(
                now.device,
                now.encoder,
                now.pipelines,
                &mut atlas,
                &mut queue.make_contiguous()[..taken],
                &batch,
                &mut now.work,
            );
            now.work.units += taken as u32;
            now.work.charged = now.work.charged.saturating_add(batch.layout.charge);
            for (tail, _) in &batch.tails {
                now.spent = now.spent.with(now.limit, Item::Tail(tail.charge()));
            }
            now.work.level_blocks += batch
                .tails
                .iter()
                .map(|(tail, _)| {
                    (tail.start()..tail.levels)
                        .map(|level| level_blocks(tail.width, tail.height, level))
                        .sum::<u32>()
                })
                .sum::<u32>();
            for job in queue.drain(..taken).collect::<Vec<_>>() {
                self.finish(job, now.frame, &mut now.done);
            }
            if !self.drain {
                break;
            }
        }
        (self.tails, self.tail_atlas) = (queue, atlas);
    }

    /// The line of the counts file.
    pub(crate) fn report_line(&self) -> String {
        let c = &self.counts;
        format!(
            "made mip levels: {} textures queued, {} done, {} dropped, {} waiting, {} skipped as DXT1 cut-outs, {} waited for a first use ({} started by a use, {} still wait), {} swaps of a view in a pinned slot; {} blocks charged (the blocks that the encoder writes; {} blocks of the levels), at most {} charged in a frame ({}); at most {} frames from the queue to the swap, the last swap at frame {}; {:.1} MB of levels queued (a texture written again counts again); at most {:.1} MB of temporaries in a frame; {:.1} MB held after a frame at most, {:.1} MB after the last; a cap of {:.1} MB of temporaries in a frame ({}), {} frames stopped at it; {} textures with Rgba8 levels ({} made again after a mark of a bump map), {:.1} MB; the GPU time: {} readings ({} bad; {} of the per-level part, {} of the batches), at most {} frames to a reading, at most {:.3} ms in a frame; {} frames stopped at a time, {} of them above it, {} above 1.5 times it; {}",
            c.queued,
            c.done,
            c.dropped,
            self.jobs.len() + self.tails.len(),
            c.skipped_cutout,
            c.unused,
            c.first_uses,
            self.unused.len(),
            c.swapped,
            c.blocks,
            c.level_blocks,
            c.blocks_most,
            self.arm(),
            c.frames_most,
            c.last_done,
            // MB of 10^6 bytes, as the renderer's "held:" line.
            c.bytes as f64 / 1e6,
            c.temporary_most as f64 / 1e6,
            c.held_most as f64 / 1e6,
            c.held_last as f64 / 1e6,
            c.cap as f64 / 1e6,
            c.cap_source.text(),
            c.capped_frames,
            c.rgba8,
            c.remade_as_bump,
            c.rgba8_bytes as f64 / 1e6,
            c.readings,
            c.bad_readings,
            c.part_readings[0],
            c.part_readings[1],
            c.delay_most,
            c.measured_most,
            c.timed,
            c.above_target,
            c.above_half_again,
            self.model_text()
        )
    }

    /// The prices of the parts, the margin and the reach of each part for the report line (D2),
    /// or that there is no reading yet.
    fn model_text(&self) -> String {
        let prices = self.model.prices();
        if prices == clock::Prices::default() {
            return "no prices (no reading)".to_owned();
        }
        format!(
            "the prices: {}; the margin {:.3} ms; the reach {}",
            prices_text(prices),
            self.model.margin(),
            reach_text(self.model.reach(BLOCKS_PER_FRAME))
        )
    }

    /// The line of the census of the W762 measurement M3: the one-level textures by their larger
    /// side and kind, and the jobs that still wait for a first use (a texture that only the UI
    /// draws, or that no draw used) by their larger side.
    pub(crate) fn census_line(&self) -> String {
        const BINS: [&str; 4] = ["16 or less", "32 or less", "64 or less", "larger"];
        let mut waiting = [0u32; 4];
        for source in self.unused.values() {
            waiting[census_bin(source.held.width(), source.held.height())] += 1;
        }
        let loaded: Vec<String> = BINS
            .iter()
            .zip(self.counts.census)
            .map(|(bin, [bc1, bc2, bc3, decoded, other])| {
                format!("{bin}: BC1 {bc1}, BC2 {bc2}, BC3 {bc3}, decoded {decoded}, other {other}")
            })
            .collect();
        let waiting: Vec<String> = BINS.iter().zip(waiting).map(|(bin, n)| format!("{bin}: {n}")).collect();
        format!(
            "made mip levels by size: the one-level textures by their larger side: {}; the jobs that still wait for a use: {}",
            loaded.join("; "),
            waiting.join(", ")
        )
    }

    /// The line of the most work of one frame (test M0), each count on its own.
    pub(crate) fn frame_line(&self) -> String {
        let FrameCounts {
            levels,
            units,
            passes,
            dispatches,
            copies,
            charged,
            level_blocks,
            tail_textures,
            batches,
        } = self.counts.frame_most;
        format!(
            "made mip levels, the most in a frame: {levels} levels, {units} items (levels and tails), {passes} compute passes, {dispatches} dispatches, {copies} copies, {charged} blocks charged, {level_blocks} blocks of the levels, {tail_textures} textures in tail batches, {batches} tail batches"
        )
    }
}

/// The prices of the parts for a report line (verdict 1061 N3): ms a level and ms for
/// [`BLOCKS_PER_FRAME`] blocks of the per-level part, and ms a tail.
fn prices_text(prices: clock::Prices) -> String {
    let levels = prices.levels.map_or("no price".to_owned(), |price| {
        format!(
            "{:.5} ms a level and {:.4} ms for {BLOCKS_PER_FRAME} blocks",
            price.level,
            price.block * f64::from(BLOCKS_PER_FRAME)
        )
    });
    let tail = prices.tail.map_or("no price".to_owned(), |ms| format!("{ms:.5} ms a tail"));
    format!("the per-level part {levels}, the batches {tail}")
}

/// The reach of the parts for a report line.
fn reach_text(reach: clock::Reach) -> String {
    format!("{} levels, {} blocks and {} tails", reach.levels, reach.blocks, reach.tails)
}

/// The bytes of the two large temporaries of level `level` of a `width` x `height` texture of
/// `block`: the `Rgba16Float` target at the encoder's width (8 bytes a texel) and the buffer of the
/// blocks. A frame's encoder holds them until its submit. The uniforms (at most 96 bytes a level)
/// are left out.
pub(crate) fn temporary_bytes(width: u32, height: u32, level: u32, block: Block) -> u64 {
    let physical_height = physical(level_side(height, level));
    let layout = level_layout(physical(level_side(width, level)), physical_height, block.bytes());
    let target = u64::from(layout.encoded_width) * u64::from(physical_height) * 8;
    let blocks = u64::from(layout.encoded_width / 4) * u64::from(physical_height / 4) * u64::from(block.bytes());
    target + blocks
}

/// The bytes of a texture of a format without blocks (a target or an atlas), all its levels and
/// layers.
fn texture_bytes(texture: &wgpu::Texture) -> u64 {
    let texel = u64::from(texture.format().block_copy_size(None).unwrap_or(0));
    let layers = u64::from(texture.depth_or_array_layers());
    (0..texture.mip_level_count())
        .map(|level| {
            let texels = u64::from(level_side(texture.width(), level)) * u64::from(level_side(texture.height(), level));
            texels * layers * texel
        })
        .sum()
}

/// The `Rgba8Unorm` texture of [`Storage::Rgba8`]: the size and the level count of the texture of
/// the handle. A pass reads the level count when it is built (the sampler's level filter, `Pass::new`),
/// so the swap of the views keeps it (verdict 1017, N1).
fn rgba8_texture(device: &wgpu::Device, width: u32, height: u32, levels: u32) -> wgpu::Texture {
    device.counted_texture(&wgpu::TextureDescriptor {
        label: Some("game texture, Rgba8 levels"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        // The tests read the levels back (`made_levels_gpu_tests`).
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::STORAGE_BINDING
            | if cfg!(test) {
                wgpu::TextureUsages::COPY_SRC
            } else {
                wgpu::TextureUsages::empty()
            },
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// A view of level `level` of `texture` alone.
fn level_view(texture: &wgpu::Texture, level: u32) -> wgpu::TextureView {
    texture.counted_view(&wgpu::TextureViewDescriptor {
        base_mip_level: level,
        mip_level_count: Some(1),
        ..Default::default()
    })
}

/// Makes level `job.next` of a job of [`Storage::Rgba8`], straight into the level: level 0 by the
/// unpack of the blocks of the texture of the handle, each level below by the filter from the
/// level above.
fn make_rgba8_level(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipelines: &Pipelines,
    job: &mut Job,
    work: &mut FrameCounts,
) {
    let level = job.next;
    let (width, height) = (job.texture.width(), job.texture.height());
    let size = [level_side(width, level), level_side(height, level)];
    let target = level_view(&job.texture, level);
    let (pipeline, group) = if level == 0 {
        let source = level_view(&job.held, 0);
        let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("made level, the unpack"),
            layout: &pipelines.unpack.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&target),
                },
            ],
        });
        (&pipelines.unpack, group)
    } else {
        let source = level_view(&job.texture, level - 1);
        let source_size = [level_side(width, level - 1), level_side(height, level - 1)];
        // No bias and no bias of the source: a store into `rgba8unorm` rounds.
        let mut words = vec![source_size[0], source_size[1], size[0], size[1], job.role.code(), 0, 0, 0];
        words.extend([0.0f32; 8].map(f32::to_bits));
        let facts = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("made level, the facts"),
            contents: bytemuck::cast_slice(&words),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("made level, the Rgba8 filter"),
            layout: &pipelines.shrink_rgba8.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&target),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: facts.as_entire_binding(),
                },
            ],
        });
        (&pipelines.shrink_rgba8, group)
    };
    // A pass of its own for each level: the next level reads this one.
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("made levels, Rgba8"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups(size[0].div_ceil(8), size[1].div_ceil(8), 1);
    drop(pass);
    work.passes += 1;
    work.dispatches += 1;
    job.next += 1;
}

/// Makes level `job.next` of the job's texture: the filter into an `Rgba16Float` of the level's
/// physical size, the encoder into a buffer, the opaque pass for BC1, and the copies.
fn make_level(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipelines: &Pipelines,
    job: &mut Job,
    block: Block,
    work: &mut FrameCounts,
) {
    let level = job.next;
    let (width, height) = (job.texture.width(), job.texture.height());
    let size = [level_side(width, level), level_side(height, level)];
    let source_size = [level_side(width, level - 1), level_side(height, level - 1)];
    let (physical_width, physical_height) = (physical(size[0]), physical(size[1]));
    let layout = level_layout(physical_width, physical_height, block.bytes());

    // The level at the encoder's width. The filter writes each column: a column past the level's
    // size repeats its last one, so the encoder reads no unwritten texel. The copy leaves the
    // blocks of those columns out.
    let target = device.counted_texture(&wgpu::TextureDescriptor {
        label: Some("made level"),
        size: wgpu::Extent3d {
            width: layout.encoded_width,
            height: physical_height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        // The source of a tail is copied into the source atlas (`tail`).
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let source = match &job.above {
        Some(above) => above.counted_view(&Default::default()),
        None => job.texture.counted_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        }),
    };
    let target_view = target.counted_view(&Default::default());
    let bias = block.bias();
    let source_bias = if job.above.is_some() { bias } else { [0.0; 4] };
    let mut words = vec![source_size[0], source_size[1], size[0], size[1], job.role.code(), 0, 0, 0];
    words.extend(bias.iter().chain(&source_bias).map(|v| v.to_bits()));
    let facts = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("made level, the facts"),
        contents: bytemuck::cast_slice(&words),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let shrink_group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("made level, the filter"),
        layout: &pipelines.shrink.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&source),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&target_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: facts.as_entire_binding(),
            },
        ],
    });

    let (blocks_wide, blocks_high) = (layout.encoded_width / 4, physical_height / 4);
    let block_count = blocks_wide * blocks_high;
    let blocks = device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some("made level, the blocks"),
        size: u64::from(block_count * block.bytes()),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    // The encoder's uniform: width, height, texture_y_offset, blocks_offset (bc1_to_5.wgsl:18).
    let sizes = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("made level, the sizes"),
        contents: bytemuck::cast_slice(&[layout.encoded_width, physical_height, 0u32, 0u32]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let encoder_pipeline = &pipelines.encoders[block.index()];
    let encode_group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("made level, the encoder"),
        layout: &encoder_pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&target_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: blocks.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: sizes.as_entire_binding(),
            },
        ],
    });

    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("made levels"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&pipelines.shrink);
        pass.set_bind_group(0, &shrink_group, &[]);
        pass.dispatch_workgroups(layout.encoded_width.div_ceil(8), physical_height.div_ceil(8), 1);
        pass.set_pipeline(encoder_pipeline);
        pass.set_bind_group(0, &encode_group, &[]);
        pass.dispatch_workgroups(blocks_wide.div_ceil(8), blocks_high.div_ceil(8), 1);
        if block == Block::Bc1 {
            let count = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("made level, the block count"),
                contents: bytemuck::cast_slice(&[block_count, 0, 0, 0]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let opaque_group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("made level, flat blocks"),
                layout: &pipelines.opaque.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: blocks.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: count.as_entire_binding(),
                    },
                ],
            });
            pass.set_pipeline(&pipelines.opaque);
            pass.set_bind_group(0, &opaque_group, &[]);
            pass.dispatch_workgroups(block_count.div_ceil(64), 1, 1);
            work.dispatches += 1;
        }
    }
    work.passes += 1;
    work.dispatches += 2;
    work.copies += 1;

    encoder.copy_buffer_to_texture(
        wgpu::TexelCopyBufferInfo {
            buffer: &blocks,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: layout.bytes_per_row,
                rows_per_image: None,
            },
        },
        wgpu::TexelCopyTextureInfo {
            texture: &job.texture,
            mip_level: level,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: physical_width,
            height: physical_height,
            depth_or_array_layers: 1,
        },
    );
    job.above = Some(target);
    job.next += 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test 1 (design section 6): the filter of each role on known texels.
    #[test]
    fn the_filter_of_each_role_gives_the_known_mean() {
        // A colour: the mean in linear light, so black and white give 0.5^(1/2.2), not 0.5.
        let black_white = [
            [0.0, 0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0, 1.0],
        ];
        let colour = shrink_texel(Role::Colour, black_white);
        assert!((colour[0] - 0.5f32.powf(1.0 / 2.2)).abs() < 1e-5, "{colour:?}");
        assert!((colour[3] - 0.5).abs() < 1e-6, "the alpha as stored: {colour:?}");
        // A spec map: the stored values.
        let spec = shrink_texel(Role::Spec, black_white);
        assert!((spec[0] - 0.5).abs() < 1e-6, "{spec:?}");
        // A normal map: unit normals stay unit normals.
        let tilted = [
            [0.8, 0.5, 0.9, 1.0],
            [0.5, 0.8, 0.9, 1.0],
            [0.5, 0.5, 1.0, 1.0],
            [0.2, 0.5, 0.9, 0.0],
        ];
        let normal = shrink_texel(Role::Normal, tilted);
        let n: Vec<f32> = normal[..3].iter().map(|v| v * 2.0 - 1.0).collect();
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        assert!((length - 1.0).abs() < 1e-5, "{normal:?}");
        assert!((normal[3] - 0.75).abs() < 1e-6, "the height as stored: {normal:?}");
    }

    /// Test 1, F5: opposite normals average to a length of 0; the level has the normal of a flat
    /// surface, not a NaN.
    #[test]
    fn opposite_normals_give_the_normal_of_a_flat_surface() {
        let opposite = [
            [1.0, 0.5, 0.5, 1.0],
            [0.0, 0.5, 0.5, 1.0],
            [1.0, 0.5, 0.5, 1.0],
            [0.0, 0.5, 0.5, 1.0],
        ];
        let normal = shrink_texel(Role::Normal, opposite);
        assert_eq!(normal, [0.5, 0.5, 1.0, 1.0]);
        // The shader has the same rule.
        assert!(FILTER.contains("if length_of_n > 1e-4 {"));
        assert!(FILTER.contains("var unit = vec3f(0.0, 0.0, 1.0);"));
    }

    /// Test 1, F2: each level is written at a size of whole blocks.
    #[test]
    fn a_level_has_the_size_of_whole_blocks() {
        let sides: Vec<u32> = (0..full_levels(1000, 12)).map(|level| level_side(1000, level)).collect();
        assert_eq!(sides, [1000, 500, 250, 125, 62, 31, 15, 7, 3, 1]);
        let physical_sides: Vec<u32> = sides.iter().map(|&s| physical(s)).collect();
        assert_eq!(physical_sides, [1000, 500, 252, 128, 64, 32, 16, 8, 4, 4]);
        assert_eq!(physical(12), 12);
        assert_eq!(physical(level_side(12, 1)), 8);
        assert_eq!(full_levels(1024, 1024), 11);
        // The blocks below level 0 (design section 4).
        let below = |w, h| (1..full_levels(w, h)).map(|level| level_blocks(w, h, level)).sum::<u32>();
        assert_eq!(below(1024, 1024), 21847);
        assert_eq!(below(2048, 2048), 87383);
    }

    /// The block sizes from wgpu are the hand-written sizes that they replaced (W771).
    #[test]
    fn the_block_sizes_from_wgpu_are_the_old_sizes() {
        assert_eq!(Block::Bc1.bytes(), 8);
        assert_eq!(Block::Bc2.bytes(), 16);
        assert_eq!(Block::Bc3.bytes(), 16);
    }

    /// F1: the encoder writes each row of blocks at a multiple of 256 bytes, so one copy takes a
    /// level; a level of one row of blocks keeps its own width and needs no row length.
    #[test]
    fn the_layout_keeps_the_row_rule_of_wgpu() {
        let layout = |encoded_width, bytes_per_row| LevelLayout {
            encoded_width,
            bytes_per_row,
        };
        // BC3, 64 wide: 16 blocks of 16 bytes = 256 bytes a row, as it is.
        assert_eq!(level_layout(64, 64, 16), layout(64, Some(256)));
        // BC3, 32 wide: 128 bytes a row, encoded at 64 texels (256 bytes).
        assert_eq!(level_layout(32, 32, 16), layout(64, Some(256)));
        // BC1, 128 wide: 32 blocks of 8 bytes = 256 bytes, as it is.
        assert_eq!(level_layout(128, 8, 8), layout(128, Some(256)));
        // BC1, 8 wide: 16 bytes a row, encoded at 128 texels.
        assert_eq!(level_layout(8, 8, 8), layout(128, Some(256)));
        // A level of one row of blocks: its own width.
        assert_eq!(level_layout(4, 4, 8), layout(4, None));
        assert_eq!(level_layout(500, 4, 16), layout(500, None));
        // 500 wide BC3: 125 x 16 = 2000 bytes, encoded at 2048 bytes (128 blocks).
        assert_eq!(level_layout(500, 500, 16), layout(512, Some(2048)));
        // Each encoded row is a multiple of 256 bytes and holds the level's own row.
        for width in (4..=2048).step_by(4) {
            for block_bytes in [8, 16] {
                let LevelLayout {
                    encoded_width,
                    bytes_per_row,
                } = level_layout(width, 8, block_bytes);
                let row = bytes_per_row.expect("two rows of blocks");
                assert_eq!(row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
                assert_eq!(encoded_width / 4 * block_bytes, row);
                assert!(encoded_width >= width && encoded_width - width < 256 / block_bytes * 4);
            }
        }
    }

    /// W762 M1 and M2: the counts line names the arm of the run, so that a log shows which stop
    /// it measured.
    #[test]
    fn the_counts_line_names_the_arm() {
        let blocks = MadeLevels::new(false, TARGET_MS).report_line();
        let all = MadeLevels::new(true, TARGET_MS).report_line();
        let mut time = MadeLevels::new(false, 0.25);
        time.time_the_work();
        let time = time.report_line();
        assert!(blocks.contains(&format!("(blocks {BLOCKS_PER_FRAME} (a test))")), "{blocks}");
        assert!(all.contains("(all at once)"), "{all}");
        assert!(time.contains("(time 0.25 ms)"), "{time}");
        assert!(time.contains("no prices (no reading)"), "{time}");
    }

    /// T4: the stop of the fill. The first item of a frame always runs; the blocks stop at their
    /// count; the time stops where the prices of the frame's items with the next pass the aim; a
    /// tail with no price of a tail takes the price of a level, with no reach; a level with no
    /// price stops at the fallback's blocks of the frame's levels; with no price of either part
    /// the frame stops at the fallback's blocks; with no limit nothing stops.
    #[test]
    fn the_fill_stops_at_the_predicted_time() {
        // Prices of powers of 2, so that the sums are exact: 1/16 ms a level, 1/4096 ms a block
        // (so a level of 1024 blocks costs its blocks), 1/16 ms a tail.
        let levels = clock::LevelPrice {
            level: 0.0625,
            block: 1.0 / 4096.0,
        };
        let prices = clock::Prices {
            levels: Some(levels),
            tail: Some(0.0625),
        };
        let time = Limit::Time {
            aim: 0.5,
            prices,
            reach: clock::Reach::ANY,
        };
        let nothing = Spent::default();
        for limit in [Limit::None, Limit::Blocks(10), time] {
            assert!(
                !limit.over(nothing, Item::Level(1_000_000)),
                "{limit:?}: the first item of a frame"
            );
        }
        let after = |limit: Limit, items: &[Item]| items.iter().fold(nothing, |spent, &item| spent.with(limit, item));
        let blocks = Limit::Blocks(10);
        assert!(!blocks.over(after(blocks, &[Item::Level(4)]), Item::Tail(6)));
        assert!(blocks.over(after(blocks, &[Item::Level(4)]), Item::Tail(7)));
        // A level of 1024 blocks is 0.25 ms; with a second of 1024 0.5 ms; of 1025 above.
        let level = after(time, &[Item::Level(1024)]);
        assert_eq!(level.ms, 0.25);
        assert!(!time.over(level, Item::Level(1024)));
        assert!(time.over(level, Item::Level(1025)));
        // A tail costs its price whatever its blocks: the level and 4 tails are 0.5 ms.
        let three_tails = after(time, &[Item::Level(1024), Item::Tail(9999), Item::Tail(1), Item::Tail(1)]);
        assert_eq!(three_tails.ms, 0.4375);
        assert!(!time.over(three_tails, Item::Tail(50_000)));
        assert!(time.over(three_tails.with(time, Item::Tail(1)), Item::Tail(1)));
        // A small level costs the price of a level, not of its 64 blocks.
        assert_eq!(after(time, &[Item::Level(64)]).ms, 0.0625);
        // No price of a tail: a tail takes the price of a level, and the reach of the tails (0
        // before their first reading) does not stop it.
        let no_tail_price = Limit::Time {
            aim: 0.5,
            prices: clock::Prices { tail: None, ..prices },
            reach: clock::Reach {
                tails: 0,
                ..clock::Reach::ANY
            },
        };
        let level = after(no_tail_price, &[Item::Level(1024)]);
        let four_tails = (0..4).fold(level, |spent, _| spent.with(no_tail_price, Item::Tail(50_000)));
        assert_eq!(four_tails.ms, 0.5);
        assert!(!no_tail_price.over(level, Item::Tail(50_000)));
        assert!(no_tail_price.over(four_tails, Item::Tail(1)));
        assert_eq!(four_tails.predicted(no_tail_price), Some(0.5));
        // No price of a level: the levels stop at the fallback's blocks of the frame's levels;
        // the tails after them stop at their own price only (verdict 1061 N1).
        let no_level_price = Limit::Time {
            aim: 0.5,
            prices: clock::Prices { levels: None, ..prices },
            reach: clock::Reach::ANY,
        };
        let level = after(no_level_price, &[Item::Level(60_000)]);
        assert!(!no_level_price.over(level, Item::Level(BLOCKS_PER_FRAME - 60_000)));
        assert!(no_level_price.over(level, Item::Level(BLOCKS_PER_FRAME - 59_999)));
        assert!(!no_level_price.over(level, Item::Tail(50_000)), "a tail with its price");
        assert_eq!(
            level.predicted(no_level_price),
            None,
            "a frame with an item of no price has no prediction"
        );
        // No price of either part: the whole frame stops at the fallback's blocks.
        let no_price = Limit::Time {
            aim: 0.5,
            prices: clock::Prices::default(),
            reach: clock::Reach::ANY,
        };
        let level = after(no_price, &[Item::Level(1024)]);
        assert!(!no_price.over(level, Item::Tail(BLOCKS_PER_FRAME - 1024)));
        assert!(no_price.over(level, Item::Tail(BLOCKS_PER_FRAME - 1023)));
        let all = after(Limit::None, &[Item::Level(u32::MAX)]);
        assert!(!Limit::None.over(all, Item::Level(u32::MAX)));
    }

    /// The extension's setting: a time above 0 is the target; 0 is the fixed budget of blocks.
    #[test]
    fn the_setting_sets_the_time_or_the_blocks() {
        let mut time = MadeLevels::new(false, TARGET_MS);
        time.time_the_work();
        time.take_setting(1.5);
        assert!(time.report_line().contains("(time 1.50 ms)"));
        let mut blocks = MadeLevels::new(false, TARGET_MS);
        blocks.time_the_work();
        blocks.take_setting(0.0);
        assert!(blocks.report_line().contains("(blocks 65536 (the setting))"));
        assert_eq!(blocks.limit(), Limit::Blocks(BLOCKS_PER_FRAME));
    }

    /// T4, the start guard (D1183; addendum 2, rule 5): each part's price is trusted up to 2 times
    /// its most count in the window. After the fallback frames of M4 (64512 blocks of levels in
    /// 0.135 ms), the first timed frame stops at 129024 blocks of levels, not where the price
    /// reaches the aim (about 238000 blocks); its reading then widens the reach.
    #[test]
    fn the_fill_stops_at_the_reach_of_the_readings() {
        let mut model = clock::CostModel::default();
        model.add_levels(9, 64_512, 0.135);
        model.add_levels(9, 64_512, 0.135);
        let reach = model.reach(BLOCKS_PER_FRAME);
        assert_eq!(
            reach,
            clock::Reach {
                levels: 18,
                blocks: 129_024,
                tails: 0
            }
        );
        let prices = model.prices();
        let time = Limit::Time { aim: 0.5, prices, reach };
        let level = Spent::default().with(time, Item::Level(64_512));
        // The price alone would go on: 129025 blocks are about 0.27 ms.
        let price = prices.levels.expect("a price of the levels");
        assert!(level.ms + price.of(64_513) < 0.5, "{prices:?}");
        assert!(!time.over(level, Item::Level(64_512)));
        assert!(time.over(level, Item::Level(64_513)), "the blocks past the reach");
        // A larger reading widens the reach; the first item of a frame still runs past it.
        model.add_levels(18, 129_024, 0.3);
        assert_eq!(model.reach(BLOCKS_PER_FRAME).blocks, 258_048);
        assert!(!time.over(Spent::default(), Item::Level(1_000_000)));
        // The levels stop at their own reach too (addendum 3, rule 5): 18 small levels of 1024
        // blocks are 0.27 ms, under the aim.
        let small = (0..18).fold(Spent::default(), |spent, _| spent.with(time, Item::Level(1024)));
        assert!(small.ms < 0.3, "{small:?}");
        assert!(time.over(small, Item::Level(1024)), "the 19th level, past the reach");
    }

    /// T4 (addendum 3, rule 3): a move of the mix of levels in either direction. After a window
    /// of large levels a frame of small ones stops by the price of a level, where the price of a
    /// block alone would take about 5 times more; after a window of small levels a frame of
    /// large ones stops by the price of a block.
    #[test]
    fn the_price_of_a_level_follows_a_move_of_the_mix() {
        let taken = |model: &clock::CostModel, blocks: u32| {
            let time = Limit::Time {
                aim: 0.4,
                prices: model.prices(),
                reach: clock::Reach::ANY,
            };
            let mut spent = Spent::default();
            while spent.items < 1000 && !time.over(spent, Item::Level(blocks)) {
                spent = spent.with(time, Item::Level(blocks));
            }
            spent.items
        };
        // Large levels of 7168 blocks in 0.015 ms: 0.015 ms a level.
        let mut large = clock::CostModel::default();
        large.add_levels(9, 64_512, 0.135);
        large.add_levels(9, 64_512, 0.135);
        // Small levels of 1500 blocks: 26 levels are 0.39 ms, 27 are 0.405 ms. Their blocks alone
        // would price 127 levels under the aim.
        assert_eq!(taken(&large, 1500), 26);
        // Small levels of 1500 blocks in 0.012 ms; a large level of 16384 blocks then costs its
        // blocks, 0.131 ms: 3 are 0.393 ms.
        let mut small = clock::CostModel::default();
        small.add_levels(40, 60_000, 0.48);
        assert_eq!(taken(&small, 16_384), 3);
    }

    /// T4, the reach of each part (verdict 1051 C1; follow-up 2, D1): after only small readings
    /// the levels still reach the fallback's blocks, so they never do less than the fallback; the
    /// tails have no floor, so after small batches they stop at 2 times the most of a reading.
    #[test]
    fn the_reach_of_the_blocks_never_falls_under_the_fallback() {
        let mut model = clock::CostModel::default();
        for _ in 0..clock::WINDOW {
            model.add_levels(1, 1056, 0.03);
            model.add_tails(1, 0.03);
        }
        let reach = model.reach(BLOCKS_PER_FRAME);
        assert_eq!(
            reach,
            clock::Reach {
                levels: 2,
                blocks: BLOCKS_PER_FRAME,
                tails: 2
            }
        );
        let time = Limit::Time {
            aim: 1000.0,
            prices: model.prices(),
            reach,
        };
        let level = Spent::default().with(time, Item::Level(1056));
        assert!(!time.over(level, Item::Level(BLOCKS_PER_FRAME - 1056)));
        assert!(time.over(level, Item::Level(BLOCKS_PER_FRAME - 1055)));
        let two_tails = level.with(time, Item::Tail(80)).with(time, Item::Tail(80));
        assert!(time.over(two_tails, Item::Tail(80)), "the third tail, past the reach");
    }

    /// T5: a reading of a frame's two parts. A part with work and no time makes a bad reading,
    /// which prices nothing; 8 bad readings in a row stop the time budget for the session, and a
    /// good reading between them starts the row again. A part with no work gives no reading of
    /// its price. A good reading of a frame that stopped at a time counts against the target.
    #[test]
    fn bad_readings_are_skipped_and_stop_the_time_budget_after_8_in_a_row() {
        let pending = |frame, tails: u32| clock::Pending {
            frame,
            levels: 2,
            blocks: 20_000,
            tails,
            predicted: Some(0.4),
        };
        let mut levels = MadeLevels::new(false, 0.5);
        levels.time_the_work();
        assert_eq!(
            levels.limit(),
            Limit::Blocks(BLOCKS_PER_FRAME),
            "the fallback before the clock"
        );
        // Frames with no batch: the per-level part with work and no time is bad.
        for frame in 0..7 {
            levels.take_reading(frame + 2, pending(frame, 0), [None, None]);
        }
        // The batches had no work: their pair is not read.
        levels.take_reading(9, pending(7, 0), [Some(0.8), None]);
        assert!(matches!(levels.clock, Clock::Untried));
        assert_eq!(
            levels.model.prices(),
            clock::Prices {
                levels: Some(clock::LevelPrice {
                    level: 0.8 / 2.0,
                    block: 0.8 / 20_000.0
                }),
                tail: None
            }
        );
        // The batches with work and no time.
        for frame in 8..15 {
            levels.take_reading(frame + 1, pending(frame, 4), [Some(0.25), None]);
            assert!(matches!(levels.clock, Clock::Untried), "{frame}");
        }
        levels.take_reading(16, pending(15, 4), [Some(0.25), None]);
        assert!(matches!(levels.clock, Clock::Off("8 bad readings in a row")));
        assert_eq!(levels.limit(), Limit::Blocks(BLOCKS_PER_FRAME));
        let c = &levels.counts;
        assert_eq!((c.readings, c.bad_readings, c.delay_most), (1, 15, 2));
        assert_eq!(c.part_readings, [1, 0]);
        assert_eq!((c.timed, c.above_target, c.above_half_again), (1, 1, 1));
        assert!(levels.report_line().contains("(blocks 65536 (8 bad readings in a row))"));

        // A frame with both parts: a price for each, and the sum of their times.
        let mut both = MadeLevels::new(false, 0.5);
        both.time_the_work();
        both.take_reading(3, pending(1, 4), [Some(0.25), Some(0.125)]);
        assert_eq!(
            both.model.prices(),
            clock::Prices {
                levels: Some(clock::LevelPrice {
                    level: 0.25 / 2.0,
                    block: 0.25 / 20_000.0
                }),
                tail: Some(0.125 / 4.0)
            }
        );
        assert_eq!(both.counts.part_readings, [1, 1]);
        assert_eq!(both.counts.measured_most, 0.375);
    }

    /// W762 design 4.3: the charge of a level is the blocks that the encoder writes. The table of
    /// section 1, one 1024 x 1024 BC1 texture: the levels of 64 and less are charged 963 blocks,
    /// not their own 343; the large levels are charged their own blocks.
    #[test]
    fn the_charge_of_a_level_is_the_blocks_that_the_encoder_writes() {
        let tail = |block| {
            (4..11)
                .map(|level| encoded_blocks(1024, 1024, level, block))
                .collect::<Vec<_>>()
        };
        assert_eq!(tail(Block::Bc1), [512, 256, 128, 64, 1, 1, 1]);
        assert_eq!((4..11).map(|level| level_blocks(1024, 1024, level)).sum::<u32>(), 343);
        // BC3 rows of 256 bytes are 64 texels: from 32 down they are encoded wider.
        assert_eq!(tail(Block::Bc3), [256, 128, 64, 32, 1, 1, 1]);
        for level in 0..4 {
            for block in [Block::Bc1, Block::Bc2, Block::Bc3] {
                assert_eq!(encoded_blocks(1024, 1024, level, block), level_blocks(1024, 1024, level));
            }
        }
        // A side that is not a power of 2: 300 x 200, level 2 is 75 x 50, physically 76 x 52, encoded
        // at 128 texels for BC1 (32 blocks a row) and at 128 for BC3 (19 blocks of 16 bytes = 304
        // bytes, rounded up to 512 bytes, 32 blocks).
        assert_eq!(encoded_blocks(300, 200, 2, Block::Bc1), 32 * 13);
        assert_eq!(encoded_blocks(300, 200, 2, Block::Bc3), 32 * 13);
    }

    /// C1 of verdict 1013: the temporaries of a level are its `Rgba16Float` target at the encoded
    /// width and its block buffer. The sum is the drained frame's figure for a 2048 BC1 texture.
    #[test]
    fn the_temporaries_of_a_level_are_its_target_and_blocks() {
        // Level 1, 1024 x 1024: 1024 x 1024 x 8 + 256 x 256 x 8.
        assert_eq!(temporary_bytes(2048, 2048, 1, Block::Bc1), 8_388_608 + 524_288);
        // Level 5, 64 x 64: encoded 128 wide (256 bytes a row of blocks).
        assert_eq!(temporary_bytes(2048, 2048, 5, Block::Bc1), 128 * 64 * 8 + 32 * 16 * 8);
        // Level 9 and below: one block, 4 x 4.
        assert_eq!(temporary_bytes(2048, 2048, 11, Block::Bc1), 4 * 4 * 8 + 8);
        let all: u64 = (1..full_levels(2048, 2048))
            .map(|level| temporary_bytes(2048, 2048, level, Block::Bc1))
            .sum();
        assert_eq!(all, 11_968_408);
    }

    /// F3: a BC1 block of three colours that uses index 3 is a cut-out; one of four colours, or of
    /// three colours without index 3, is not.
    #[test]
    fn a_dxt1_cutout_is_found() {
        let block = |first: u16, second: u16, indexes: u32| {
            let mut b = Vec::new();
            b.extend_from_slice(&first.to_le_bytes());
            b.extend_from_slice(&second.to_le_bytes());
            b.extend_from_slice(&indexes.to_le_bytes());
            b
        };
        assert!(
            !has_cutout(&block(0xF800, 0x001F, 0xFFFF_FFFF)),
            "four colours: index 3 is a colour"
        );
        assert!(!has_cutout(&block(0x001F, 0xF800, 0xAAAA_AAAA)), "three colours, no index 3");
        assert!(has_cutout(&block(0x001F, 0xF800, 0x0000_00C0)), "three colours, index 3 once");
        assert!(
            has_cutout(&block(0x1234, 0x1234, 0x3000_0000)),
            "equal colours read as three colours"
        );
    }

    /// Which textures get made levels.
    #[test]
    fn only_one_level_block_textures_that_stay_get_levels() {
        let bc3 = wgpu::TextureFormat::Bc3RgbaUnorm;
        assert!(wanted(1, 1024, 512, bc3, 0, false));
        assert!(wanted(1, 8, 8, wgpu::TextureFormat::Bc1RgbaUnorm, TEXTURE_SPEC_MAP, false));
        assert!(!wanted(2, 1024, 512, bc3, 0, false), "the file has levels");
        assert!(!wanted(1, 4, 512, bc3, 0, false), "a side under 8");
        assert!(!wanted(1, 1024, 512, bc3, TEXTURE_DYNAMIC, false), "the game writes it again");
        assert!(!wanted(1, 1024, 512, bc3, 0, true), "decoded to pixels");
        assert!(
            !wanted(1, 1024, 512, wgpu::TextureFormat::Bgra8Unorm, 0, false),
            "not a block format"
        );
        assert_eq!(Role::of_flags(TEXTURE_NORMAL_MAP), Role::Normal);
        assert_eq!(Role::of_flags(TEXTURE_SPEC_MAP), Role::Spec);
        assert_eq!(Role::of_flags(0), Role::Colour);
    }

    /// Verdict 1017: a bump map gets `Rgba8Unorm` levels by the plain mean; the other roles keep
    /// the blocks of their format.
    #[test]
    fn a_bump_map_gets_rgba8_levels_by_the_plain_mean() {
        assert_eq!(Storage::of(Block::Bc3, Role::Bump), Storage::Rgba8);
        assert_eq!(Storage::of(Block::Bc1, Role::Bump), Storage::Rgba8);
        for role in [Role::Colour, Role::Normal, Role::Spec] {
            assert_eq!(Storage::of(Block::Bc3, role), Storage::Blocks(Block::Bc3), "{role:?}");
        }
        let texels = [
            [0.0, 0.2, 1.0, 0.0],
            [1.0, 0.4, 0.0, 1.0],
            [0.0, 0.6, 1.0, 0.0],
            [1.0, 0.8, 0.0, 1.0],
        ];
        assert_eq!(shrink_texel(Role::Bump, texels), [0.5, 0.5, 0.5, 0.5]);
        assert_eq!(Role::Bump.code(), Role::Spec.code());
    }

    /// The encoder is the pinned file of the submodule, with the entry points and the uniform that
    /// the driver here fills; the pass that keeps a flat block opaque reads the words of BC1.
    #[test]
    fn the_encoder_has_the_interface_of_the_driver() {
        for entry in ["fn compress_bc1(", "fn compress_bc2(", "fn compress_bc3("] {
            assert_eq!(ENCODER.matches(entry).count(), 1, "{entry}");
        }
        assert!(ENCODER.contains("struct Uniforms {\n    width: u32,\n    height: u32,\n    texture_y_offset: u32,\n    blocks_offset: u32,\n}") || ENCODER.contains("struct Uniforms {\r\n    width: u32,\r\n    height: u32,\r\n    texture_y_offset: u32,\r\n    blocks_offset: u32,\r\n}"));
        assert!(ENCODER.contains("@group(0) @binding(0) var source_texture: texture_2d<f32>;"));
        assert!(ENCODER.contains("@group(0) @binding(1) var<storage, read_write> block_buffer: array<u32>;"));
        assert!(ENCODER.contains("@group(0) @binding(2) var<uniform> uniforms: Uniforms;"));
        assert!(ENCODER.contains("Copyright (c) 2016-2024, Intel Corporation"));
    }

    /// Both shaders are valid WGSL for naga.
    #[test]
    fn the_shaders_are_valid() {
        crate::assert_wgsl("made levels, the filter", &level_shaders());
        let rgba8 = rgba8_shaders();
        assert!(rgba8.contains("texture_storage_2d<rgba8unorm, write>") && !rgba8.contains("rgba16float"));
        crate::assert_wgsl("made levels, Rgba8", &rgba8);
        crate::assert_wgsl("made levels, flat blocks", OPAQUE);
        crate::assert_wgsl("made levels, the encoder", ENCODER);
        let encoder = encoder_shader();
        assert_eq!(encoder.matches("+ uniforms.texture_y_offset;").count(), 4);
        crate::assert_wgsl("made levels, the encoder with the row offset", &encoder);
    }
}
