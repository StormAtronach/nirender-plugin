//! The texture formats (D3DFORMAT) of the plugin and of the helper: one table (A3c of the
//! renderer simplification audit).
//!
//! This file is the one home of the table. The plugin crate has it as `texture_formats`, and the
//! host crate (`host/src/lib.rs`) reads the same file with a `#[path]` module: the two crates
//! share no dependency, and copies drifted (A8, L8 and A8L8 were streamed at 1 or 2 bytes a
//! pixel to a helper that expected 4; V8U8 and L6V5U5 at 4 to a helper that read 2). The file
//! uses nothing of either crate.
//!
//! Each row says:
//! - how a level of the format lies in the stream: blocks of 4 x 4 pixels with
//!   [`Format::block_bytes`], or tight rows of [`Format::pixel_bytes`] a pixel. The plugin's lock
//!   gives the game rows of that many bytes (`own_host::lock_level`), and its unlock sends the
//!   level as it is; the helper reads the same ([`level_size`]);
//! - whether own_device accepts it for a texture, for a target of draws and for a depth buffer
//!   (`own_device::d3d_check_device_format`);
//! - how the helper makes it ([`Made`]). A target of draws is made in the helper's own format
//!   whatever its row (`Renderer::render_texture`); the column is for a texture that the game
//!   writes.
//!
//! Every format that own_device accepts for a texture or a target is one that the helper makes:
//! the game keeps the accepted lists of the testing computer (it does not start with a shorter
//! list), and the helper widens the formats that the GPU has no match for.

/// A format of the GPU, named here without wgpu (the plugin has none); the helper maps it
/// (`d3d::texture_format`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gpu {
    /// 4 bytes a pixel, blue first, unsigned.
    Bgra8,
    /// 4 bytes a pixel, signed: R G B A.
    Snorm8,
    /// The blocks of DXT1.
    Bc1,
    /// The blocks of DXT2 and DXT3.
    Bc2,
    /// The blocks of DXT4 and DXT5.
    Bc3,
    /// The blocks of BC7.
    Bc7,
}

/// How the helper makes a texture of a format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// Not a texture of the helper: a depth format, a palette format, R8G8B8. A texture of it
    /// is counted and dropped.
    No,
    /// The stream's bytes as they are.
    AsIs(Gpu),
    /// The stream's bytes with an alpha of 255 in each pixel: the fourth byte is not used.
    Opaque(Gpu),
    /// The stream's pixels widened on the CPU to 4 bytes ([`widen`]).
    Widen(Gpu),
}

/// A row of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    /// The D3DFORMAT number; a FourCC for a block format.
    pub d3d: u32,
    pub name: &'static str,
    /// The bytes of a block of 4 x 4 pixels; 0 for a format without blocks.
    pub block_bytes: u32,
    /// The bytes of a pixel in the stream; 0 for a block format.
    pub pixel_bytes: u32,
    /// own_device accepts it for a texture (`CheckDeviceFormat` with no usage).
    pub texture: bool,
    /// own_device accepts it for a texture that the game draws into (usage 1).
    pub target: bool,
    /// own_device accepts it for a depth buffer (usage 2).
    pub depth: bool,
    pub made: Made,
}

/// 'DXT1' to 'DXT5', and MGE XE's 'BC7 ' (`MGE_D3DFMT_BC7`), the FourCCs of the block formats.
pub const DXT1: u32 = 0x3154_5844;
pub const DXT2: u32 = 0x3254_5844;
pub const DXT3: u32 = 0x3354_5844;
pub const DXT4: u32 = 0x3454_5844;
pub const DXT5: u32 = 0x3554_5844;
pub const BC7: u32 = 0x2037_4342;

const fn row(d3d: u32, name: &'static str, pixel_bytes: u32, accepted: Accepted, made: Made) -> Format {
    Format {
        d3d,
        name,
        block_bytes: 0,
        pixel_bytes,
        texture: !matches!(accepted, Accepted::No | Accepted::Depth),
        target: matches!(accepted, Accepted::Target),
        depth: matches!(accepted, Accepted::Depth),
        made,
    }
}

const fn blocks(d3d: u32, name: &'static str, block_bytes: u32, accepted: Accepted, made: Made) -> Format {
    Format {
        block_bytes,
        pixel_bytes: 0,
        ..row(d3d, name, 0, accepted, made)
    }
}

/// What own_device accepts a format for.
#[derive(Clone, Copy)]
enum Accepted {
    No,
    Texture,
    /// A texture and a target of draws.
    Target,
    Depth,
}

use Accepted::{Depth, Target, Texture};
use Gpu::*;
use Made::{AsIs, No, Opaque, Widen};

/// The table. The accepted columns are what the Direct3D of the testing computer accepted: the
/// game does not start with a shorter list.
pub const FORMATS: [Format; 28] = [
    row(20, "R8G8B8", 3, Accepted::No, No),
    row(21, "A8R8G8B8", 4, Target, AsIs(Bgra8)),
    row(22, "X8R8G8B8", 4, Target, Opaque(Bgra8)),
    row(23, "R5G6B5", 2, Target, Widen(Bgra8)),
    row(24, "X1R5G5B5", 2, Target, Widen(Bgra8)),
    row(25, "A1R5G5B5", 2, Target, Widen(Bgra8)),
    row(26, "A4R4G4B4", 2, Texture, Widen(Bgra8)),
    row(28, "A8", 1, Target, Widen(Bgra8)),
    row(30, "X4R4G4B4", 2, Texture, Widen(Bgra8)),
    row(40, "A8P8", 2, Accepted::No, No),
    row(41, "P8", 1, Accepted::No, No),
    row(50, "L8", 1, Target, Widen(Bgra8)),
    row(51, "A8L8", 2, Target, Widen(Bgra8)),
    row(52, "A4L4", 1, Texture, Widen(Bgra8)),
    row(60, "V8U8", 2, Target, Widen(Snorm8)),
    row(61, "L6V5U5", 2, Target, Widen(Snorm8)),
    row(62, "X8L8V8U8", 4, Target, Widen(Snorm8)),
    row(63, "Q8W8V8U8", 4, Target, AsIs(Snorm8)),
    row(64, "V16U16", 4, Target, Widen(Snorm8)),
    row(75, "D24S8", 4, Depth, No),
    row(77, "D24X8", 4, Depth, No),
    row(80, "D16", 2, Depth, No),
    blocks(DXT1, "DXT1", 8, Texture, AsIs(Bc1)),
    // DXT2 and DXT4 are DXT3 and DXT5 with a note that the colours are multiplied by the alpha;
    // the texels are read the same.
    blocks(DXT2, "DXT2", 16, Texture, AsIs(Bc2)),
    blocks(DXT3, "DXT3", 16, Texture, AsIs(Bc2)),
    blocks(DXT4, "DXT4", 16, Texture, AsIs(Bc3)),
    blocks(DXT5, "DXT5", 16, Texture, AsIs(Bc3)),
    // MGE XE's DDS reader patch marks a BC7 texture; the game does not ask for it.
    blocks(BC7, "BC7", 16, Accepted::No, AsIs(Bc7)),
];

/// The row of a D3DFORMAT, [`None`] for a format that the table does not have.
pub fn format(d3d: u32) -> Option<&'static Format> {
    FORMATS.iter().find(|row| row.d3d == d3d)
}

/// The bytes of a level of `width` x `height` in the stream, and the bytes of one of its rows (a
/// row of blocks for a block format). A format that the table does not have counts as 4 bytes a
/// pixel.
pub fn level_size(d3d: u32, width: u32, height: u32) -> (usize, u32) {
    let (width, height) = (width.max(1), height.max(1));
    let (block, pixel) = format(d3d).map_or((0, 4), |row| (row.block_bytes, row.pixel_bytes));
    if block != 0 {
        let across = width.div_ceil(4);
        return ((across * height.div_ceil(4) * block) as usize, across * block);
    }
    ((width * height * pixel) as usize, width * pixel)
}

/// The pixels of 4 bytes for the GPU of a format that the helper widens ([`Made::Widen`]), from
/// the stream's pixels: blue, green, red, alpha for [`Gpu::Bgra8`]; four signed numbers for
/// [`Gpu::Snorm8`]. Direct3D reads 1 for a colour channel or an alpha that a format does not
/// have, and 0 for the colour of A8.
pub fn widen(d3d: u32, source: &[u8]) -> Vec<u8> {
    match d3d {
        23..=26 | 30 => widen_16_bits(d3d, source),
        28 => source.iter().flat_map(|&a| [0, 0, 0, a]).collect(),
        50 => source.iter().flat_map(|&l| [l, l, l, 255]).collect(),
        51 => source
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        52 => source
            .iter()
            .flat_map(|&p| {
                let l = (p & 15) * 17;
                [l, l, l, (p >> 4) * 17]
            })
            .collect(),
        // V16U16: the high byte of each signed number.
        64 => source
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[1], p[3], 127, 127])
            .collect(),
        60..=62 => bump_pixels(d3d, source),
        // Not a widened format: the pixels as they are.
        _ => source.to_vec(),
    }
}

/// Makes pixels with the bytes blue, green, red, alpha from pixels with 16 bits. map_fog reads
/// the fog texture with it, as the helper widens it.
pub fn widen_16_bits(d3d: u32, source: &[u8]) -> Vec<u8> {
    let wide = |value: u16, bits: u32| -> u8 { ((value as u32 * 255 + ((1 << bits) - 1) / 2) / ((1 << bits) - 1)) as u8 };
    let mut pixels = Vec::with_capacity(source.len() * 2);
    for pair in source.as_chunks::<2>().0 {
        let p = u16::from_le_bytes([pair[0], pair[1]]);
        let (red, green, blue, alpha) = match d3d {
            23 => (wide(p >> 11, 5), wide(p >> 5 & 63, 6), wide(p & 31, 5), 255),
            24 => (wide(p >> 10 & 31, 5), wide(p >> 5 & 31, 5), wide(p & 31, 5), 255),
            25 => (
                wide(p >> 10 & 31, 5),
                wide(p >> 5 & 31, 5),
                wide(p & 31, 5),
                if p >> 15 != 0 { 255 } else { 0 },
            ),
            30 => (wide(p >> 8 & 15, 4), wide(p >> 4 & 15, 4), wide(p & 15, 4), 255),
            _ => (wide(p >> 8 & 15, 4), wide(p >> 4 & 15, 4), wide(p & 15, 4), wide(p >> 12, 4)),
        };
        pixels.extend_from_slice(&[blue, green, red, alpha]);
    }
    pixels
}

/// Makes pixels with the bytes U, V, luminance, alpha for a GPU format with four signed numbers,
/// from V8U8, L6V5U5 or X8L8V8U8. The GPU has no format with a sign on U and V only. So the
/// luminance, from 0 to 1 in the source, is written as a number from 0 to 127, which the GPU reads
/// as 0 to 1. Direct3D reads 1 for a channel that a format does not have: the byte 127, for the
/// alpha of each format and for the luminance of V8U8.
fn bump_pixels(d3d: u32, source: &[u8]) -> Vec<u8> {
    // A number from 0 to `top` as a number from 0 to 127, rounded.
    let luminance = |value: u32, top: u32| ((value * 127 + top / 2) / top) as u8;
    if d3d == 60 {
        return source
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], 127, 127])
            .collect();
    }
    if d3d == 62 {
        return source
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], luminance(pixel[2] as u32, 255), 127])
            .collect();
    }
    // A number with a sign and 5 bits as one with 8 bits: 15 is 127, and -16 reads as -1.
    let signed = |value: u16| ((((value & 31) as i32 ^ 16) - 16) * 127 / 15).clamp(-128, 127) as i8 as u8;
    source
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|pair| {
            let p = u16::from_le_bytes([pair[0], pair[1]]);
            [signed(p), signed(p >> 5), luminance((p >> 10) as u32, 63), 127]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_format_has_one_row() {
        for (index, row) in FORMATS.iter().enumerate() {
            assert_eq!(format(row.d3d).map(|found| found.name), Some(row.name));
            assert!(FORMATS[..index].iter().all(|other| other.d3d != row.d3d), "{}", row.name);
            // A row has blocks or pixels, not both.
            assert!((row.block_bytes == 0) != (row.pixel_bytes == 0), "{}", row.name);
        }
    }

    /// The game gets no format that the helper drops.
    #[test]
    fn every_accepted_texture_or_target_is_made_by_the_helper() {
        for row in &FORMATS {
            if row.texture || row.target {
                assert_ne!(row.made, Made::No, "{}", row.name);
            }
            // A target is a texture too, and a depth format is neither.
            assert!(!row.target || row.texture, "{}", row.name);
            assert!(!row.depth || !(row.texture || row.made != Made::No), "{}", row.name);
            // The GPU formats of blocks go with block rows, the others with pixel rows.
            let gpu = match row.made {
                Made::No => continue,
                Made::AsIs(gpu) | Made::Opaque(gpu) | Made::Widen(gpu) => gpu,
            };
            let block_bytes = match gpu {
                Gpu::Bgra8 | Gpu::Snorm8 => 0,
                Gpu::Bc1 => 8,
                Gpu::Bc2 | Gpu::Bc3 | Gpu::Bc7 => 16,
            };
            assert_eq!(row.block_bytes, block_bytes, "{}", row.name);
            // A copy is already 4 bytes a pixel on the GPU.
            if let Made::AsIs(Gpu::Bgra8 | Gpu::Snorm8) | Made::Opaque(_) = row.made {
                assert_eq!(row.pixel_bytes, 4, "{}", row.name);
            }
        }
    }

    /// The sizes of the stream at sizes that are not multiples of 4 too: blocks round up.
    #[test]
    fn the_level_sizes_are_whole_blocks_or_tight_rows() {
        for row in &FORMATS {
            for (width, height) in [(1u32, 1u32), (2, 3), (4, 4), (5, 7), (64, 32), (127, 9)] {
                let expected = if row.block_bytes != 0 {
                    let across = width.div_ceil(4);
                    (
                        (across * height.div_ceil(4) * row.block_bytes) as usize,
                        across * row.block_bytes,
                    )
                } else {
                    ((width * height * row.pixel_bytes) as usize, width * row.pixel_bytes)
                };
                assert_eq!(
                    level_size(row.d3d, width, height),
                    expected,
                    "{} {width} x {height}",
                    row.name
                );
            }
        }
        assert_eq!(level_size(DXT1, 1, 1), (8, 8));
        assert_eq!(level_size(DXT5, 6, 5), (64, 32));
        assert_eq!(level_size(50, 5, 3), (15, 5));
        assert_eq!(level_size(60, 5, 3), (30, 10));
        // A format of no row, and a size of 0.
        assert_eq!(level_size(99, 3, 2), (24, 12));
        assert_eq!(level_size(21, 0, 0), (4, 4));
    }

    /// A widened level has 4 bytes for each pixel of the stream's level.
    #[test]
    fn a_widened_level_has_4_bytes_a_pixel() {
        for row in FORMATS.iter().filter(|row| matches!(row.made, Made::Widen(_))) {
            for (width, height) in [(1, 1), (3, 5), (16, 8)] {
                let (size, _) = level_size(row.d3d, width, height);
                assert_eq!(
                    widen(row.d3d, &vec![0x5a; size]).len(),
                    (width * height * 4) as usize,
                    "{}",
                    row.name
                );
            }
        }
    }

    #[test]
    fn the_luminance_and_alpha_formats_widen_to_grey() {
        assert_eq!(widen(28, &[9]), [0, 0, 0, 9]);
        assert_eq!(widen(50, &[9]), [9, 9, 9, 255]);
        assert_eq!(widen(51, &[9, 200]), [9, 9, 9, 200]);
        assert_eq!(widen(52, &[0xf1]), [17, 17, 17, 255]);
        // X4R4G4B4 is A4R4G4B4 with an alpha of 1.
        assert_eq!(widen(30, &0x0f84u16.to_le_bytes()), [68, 136, 255, 255]);
        assert_eq!(widen(26, &0x0f84u16.to_le_bytes()), [68, 136, 255, 0]);
        // V16U16: U -32768 and V 32767 read as -1 and 1.
        assert_eq!(widen(64, &[0x00, 0x80, 0xff, 0x7f]), [0x80, 0x7f, 127, 127]);
    }
}
