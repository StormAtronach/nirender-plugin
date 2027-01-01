//! Whether a `_spec` map is a PBR map or a specular map of the old kind.
//!
//! Both kinds have the same name. OpenMW defines `_spec` as the specular colour, and mods use it so
//! today; the PBR sets took the name for their own numbers. A map of the old kind, OpenMW's own, is
//! the picture of a colour: one colour, grey or a warm metal, at different strengths. A PBR map holds a different number in each channel, so its
//! colours do not lie along one colour, or the mean is a colour that no metal has.
//!
//! The blue says nothing: it is the ambient occlusion in the sets for wareya's shaders, and the
//! sets for zesterer's shaders do not promise it.

/// How far the colours of an old map lie from its mean colour at other strengths, at most. 31 old
/// maps of 12 mods have 0.00 to 0.09. Of 4,341 PBR maps of two sets, one has a grey or warm mean,
/// with 0.21 (2027-01-01).
const SPREAD: f32 = 0.14;
/// How much the green of an old map is above its red, and its blue above its green, at most.
const COLD: f32 = 0.05;
/// The most blocks, or texels, that are read along a side of the map: some tens of microseconds.
const SIDE: usize = 64;

const DXT1: u32 = u32::from_le_bytes(*b"DXT1");
const DXT3: u32 = u32::from_le_bytes(*b"DXT3");
const DXT5: u32 = u32::from_le_bytes(*b"DXT5");
/// `D3DFMT_A8R8G8B8` and `D3DFMT_X8R8G8B8`: blue is the first byte.
const ARGB: [u32; 2] = [21, 22];

/// True when the largest level of a map is a PBR map by the rule above; [`None`] for a format that
/// is not read here, or too few bytes.
pub fn is_pbr(d3d_format: u32, width: usize, height: usize, pixels: &[u8]) -> Option<bool> {
    let Colours { mean: [r, g, b], spread } = colours(d3d_format, width, height, pixels)?;
    Some(spread > SPREAD || g - r > COLD || b - g > COLD)
}

/// What the rule looks at, each number from 0 to 1.
#[derive(Debug)]
struct Colours {
    mean: [f32; 3],
    /// The root of the mean square distance of the colours from the line through black and the mean.
    spread: f32,
}

/// The colours of a grid of the blocks or the texels of a level.
fn colours(d3d_format: u32, width: usize, height: usize, pixels: &[u8]) -> Option<Colours> {
    let (cells, bytes) = match d3d_format {
        DXT1 => ([width.div_ceil(4), height.div_ceil(4)], 8),
        DXT3 | DXT5 => ([width.div_ceil(4), height.div_ceil(4)], 16),
        _ if ARGB.contains(&d3d_format) => ([width, height], 4),
        _ => return None,
    };
    if cells.contains(&0) || pixels.len() < cells[0] * cells[1] * bytes {
        return None;
    }
    let [across, down] = cells.map(|side| side.min(SIDE));
    let mut sum = [0.0f32; 3];
    // The sums of the products of two channels.
    let mut products = [[0.0f32; 3]; 3];
    for row in 0..down {
        for column in 0..across {
            // The middle of each part of the map.
            let x = (2 * column + 1) * cells[0] / (2 * across);
            let y = (2 * row + 1) * cells[1] / (2 * down);
            let cell = &pixels[(y * cells[0] + x) * bytes..][..bytes];
            let colour = if bytes == 4 {
                [cell[2], cell[1], cell[0]].map(|value| f32::from(value) / 255.0)
            } else {
                block(&cell[bytes - 8..], d3d_format == DXT1)
            };
            for (first, products) in products.iter_mut().enumerate() {
                sum[first] += colour[first];
                for (second, product) in products.iter_mut().enumerate() {
                    *product += colour[first] * colour[second];
                }
            }
        }
    }
    let count = (across * down) as f32;
    let length = sum.iter().map(|sum| sum * sum).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
    // The square of a colour's distance from the line is its own square less that of its part
    // along the line.
    let whole: f32 = (0..3).map(|channel| products[channel][channel]).sum();
    let along: f32 = (0..3)
        .flat_map(|first| (0..3).map(move |second| (first, second)))
        .map(|(first, second)| sum[first] * products[first][second] * sum[second])
        .sum::<f32>()
        / (length * length);
    Some(Colours {
        mean: sum.map(|sum| sum / count),
        spread: ((whole - along).max(0.0) / count).sqrt(),
    })
}

/// The mean colour of the 16 texels of a colour block. `three`: a block of DXT1, which has three
/// colours and black when its first colour is not the larger one.
fn block(bytes: &[u8], three: bool) -> [f32; 3] {
    let ends = [0, 2].map(|at| u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let [first, second] = ends.map(|end| {
        [
            f32::from(end >> 11) / 31.0,
            f32::from((end >> 5) & 63) / 63.0,
            f32::from(end & 31) / 31.0,
        ]
    });
    let parts = if three && ends[0] <= ends[1] {
        [[1.0, 0.0], [0.0, 1.0], [0.5, 0.5], [0.0, 0.0]]
    } else {
        [[1.0, 0.0], [0.0, 1.0], [2.0 / 3.0, 1.0 / 3.0], [1.0 / 3.0, 2.0 / 3.0]]
    };
    let picks = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let mut weights = [0.0f32; 2];
    for texel in 0..16 {
        let part = parts[(picks >> (2 * texel) & 3) as usize];
        weights[0] += part[0] / 16.0;
        weights[1] += part[1] / 16.0;
    }
    core::array::from_fn(|channel| first[channel] * weights[0] + second[channel] * weights[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A colour of 5, 6 and 5 bits.
    fn packed(r: u16, g: u16, b: u16) -> [u8; 2] {
        (r << 11 | g << 5 | b).to_le_bytes()
    }

    /// A map of 128 x 64 whose blocks all have the two colours and the picks.
    fn blocks(format: u32, ends: [[u8; 2]; 2], picks: u32) -> Vec<u8> {
        let mut block = vec![0xff; if format == DXT1 { 0 } else { 8 }];
        block.extend(ends.concat());
        block.extend(picks.to_le_bytes());
        block.repeat(32 * 16)
    }

    #[test]
    fn a_map_of_one_colour_is_an_old_map_only_when_it_is_grey_or_warm() {
        // Metal 0.1, roughness 0.6, occlusion 1; a smooth metal with no green; and a grey and a warm
        // shine.
        for (colour, pbr) in [
            ([3, 38, 31], true),
            ([27, 19, 27], true),
            ([15, 31, 15], false),
            ([15, 25, 7], false),
        ] {
            let end = packed(colour[0], colour[1], colour[2]);
            for format in [DXT1, DXT3, DXT5] {
                let map = blocks(format, [end, end], 0);
                assert_eq!(is_pbr(format, 128, 64, &map), Some(pbr), "{format:#x} {colour:?}");
            }
            let texel = [colour[2] * 8, colour[1] * 4, colour[0] * 8, 255].map(|value| value as u8);
            assert_eq!(is_pbr(21, 128, 64, &texel.repeat(128 * 64)), Some(pbr), "{colour:?}");
        }
    }

    #[test]
    fn a_grey_mean_is_an_old_map_only_when_each_block_is_grey() {
        // Half of the blocks each, both with the same mean of about a half in each channel: one grey
        // at two strengths, and metal and smoothness that change apart from each other.
        let halves = |first: [u16; 3], second: [u16; 3]| {
            let map = |colour: [u16; 3]| {
                let end = packed(colour[0], colour[1], colour[2]);
                blocks(DXT5, [end, end], 0)
            };
            let mut all = map(first);
            all.extend(map(second));
            is_pbr(DXT5, 128, 128, &all)
        };
        assert_eq!(halves([6, 12, 6], [25, 50, 25]), Some(false));
        assert_eq!(halves([6, 50, 16], [25, 12, 16]), Some(true));
    }

    #[test]
    fn the_mean_of_a_block_takes_its_four_or_three_colours() {
        let (white, black) = (packed(31, 63, 31), packed(0, 0, 0));
        // Each texel the third colour: two thirds, or a half in the form with black.
        let third = 0xaaaa_aaaa;
        let near = |format, ends, wanted: f32| {
            let mean = colours(format, 128, 64, &blocks(format, ends, third)).unwrap().mean;
            assert!(mean.iter().all(|value| (value - wanted).abs() < 1e-4), "{mean:?} {wanted}");
        };
        near(DXT1, [white, black], 2.0 / 3.0);
        near(DXT1, [black, white], 0.5);
        near(DXT5, [black, white], 1.0 / 3.0);
    }

    #[test]
    fn a_format_or_a_size_that_is_not_read_gives_no_answer() {
        assert_eq!(is_pbr(u32::from_le_bytes(*b"BC7 "), 4, 4, &[0; 16]), None);
        assert_eq!(is_pbr(DXT5, 128, 64, &[0; 100]), None);
        assert_eq!(is_pbr(DXT5, 0, 0, &[]), None);
        // A map smaller than a block.
        assert_eq!(is_pbr(DXT1, 1, 1, &[0; 8]), Some(false));
    }

    /// The real sets, for a check by hand: `PBR_MAPS=<folder>` with DDS files. It prints the counts, and
    /// the warm or grey maps nearest to the limit.
    #[test]
    #[ignore = "needs a folder of maps"]
    fn the_maps_of_a_folder() {
        let mut folders = vec![std::path::PathBuf::from(std::env::var("PBR_MAPS").expect("PBR_MAPS"))];
        let (mut pbr, mut old, mut not_read) = (0, Vec::new(), 0);
        let mut near = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if path.is_dir() {
                    folders.push(path);
                } else if name.ends_with("_spec.dds") {
                    let bytes = std::fs::read(&path).unwrap();
                    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                    let format = if word(84) == 0 { 21 } else { word(84) };
                    let (width, height) = (word(16) as usize, word(12) as usize);
                    if let Some(Colours { mean: [r, g, b], spread }) = colours(format, width, height, &bytes[128..]) {
                        if g - r <= COLD && b - g <= COLD {
                            near.push((spread, name.clone()));
                        }
                    }
                    match is_pbr(format, width, height, &bytes[128..]) {
                        Some(true) => pbr += 1,
                        Some(false) => old.push(name),
                        None => not_read += 1,
                    }
                }
            }
        }
        println!(
            "pbr {pbr}, old {}, not read {not_read}: {:?}",
            old.len(),
            &old[..old.len().min(200)]
        );
        near.sort_by(|a, b| (a.0 - SPREAD).abs().total_cmp(&(b.0 - SPREAD).abs()));
        println!("warm or grey, the nearest to {SPREAD}: {:.3?}", &near[..near.len().min(12)]);
    }
}
