//! Whether a `_spec` map is a PBR map or a specular map of the old kind.
//!
//! Both kinds have the same name. An old map holds the colour of the shine (grey, or a warm metal
//! colour); a PBR map holds a different number in each channel. Its blue is the ambient occlusion,
//! which is near 1 on most surfaces, so its mean blue is above its mean red and green. In 31 old
//! maps of 12 mods that never is so; of 4,341 PBR maps of two sets, 51 fail the rule, most of them
//! leaves and skies with black empty parts (2026-12-22). A file of the set (`pbr_maps::Layout::listed`) takes its textures out of the
//! question.

/// How much the mean blue of a PBR map is above its mean red and its mean green.
const BLUE_ABOVE: f32 = 0.05;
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
    let [r, g, b] = mean(d3d_format, width, height, pixels)?;
    Some(b - r.max(g) > BLUE_ABOVE)
}

/// The mean colour of a grid of the blocks or the texels of a level, 0 to 1.
fn mean(d3d_format: u32, width: usize, height: usize, pixels: &[u8]) -> Option<[f32; 3]> {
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
            for (sum, value) in sum.iter_mut().zip(colour) {
                *sum += value;
            }
        }
    }
    Some(sum.map(|sum| sum / (across * down) as f32))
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
    fn a_map_with_high_blue_is_a_pbr_map_in_each_format() {
        // Metal 0.1, roughness 0.6, occlusion 1; and a grey and a warm shine.
        for (colour, pbr) in [([3, 38, 31], true), ([15, 31, 15], false), ([15, 25, 7], false)] {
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
    fn the_mean_of_a_block_takes_its_four_or_three_colours() {
        let (white, black) = (packed(31, 63, 31), packed(0, 0, 0));
        // Each texel the third colour: two thirds, or a half in the form with black.
        let third = 0xaaaa_aaaa;
        let near = |format, ends, wanted: f32| {
            let mean = mean(format, 128, 64, &blocks(format, ends, third)).unwrap();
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

    /// The real sets, for a check by hand: `PBR_MAPS=<folder>` with DDS files, one line of counts.
    #[test]
    #[ignore = "needs a folder of maps"]
    fn the_maps_of_a_folder() {
        let mut folders = vec![std::path::PathBuf::from(std::env::var("PBR_MAPS").expect("PBR_MAPS"))];
        let (mut pbr, mut old, mut not_read) = (0, Vec::new(), 0);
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
                    match is_pbr(format, word(16) as usize, word(12) as usize, &bytes[128..]) {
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
    }
}
