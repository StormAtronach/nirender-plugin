//! The bone influences of the shapes that a packed vertex cannot hold. The packed vertex of a
//! skinned shape holds only 4 bones whose weights sum to 1. A shape that the game skins in software
//! (MWSE's flag on the geometry) has every influence with its raw weight, as
//! `NiSkinInstance::Deform` 0x6FA000 sums them. Another shape with a vertex of more than 4 has
//! every influence with the weights that sum to 1 (the plugin's `every_influence`).
//!
//! One storage buffer holds the lists of all such geometries ([`crate::storage_lists`]),
//! because the vertex shader reads it from one binding. A vertex of such a geometry holds its
//! first entry and its count in the floats of its weights, and [`moved_vertices`] moves the
//! first entry by the range of its geometry.

/// The bytes of an entry of the list: the bone (u32) and its weight (f32).
pub(crate) const ENTRY_BYTES: u64 = 8;
/// The vertex format of a geometry with a list: this bit on the format of a skinned vertex. It
/// is above the bits of a real format here: the plugin writes no sizes of coordinate sets.
pub(crate) const FVF_INFLUENCES: u32 = 0x4000_0000;
/// The bytes of a skinned vertex before its first weight: the position.
const WEIGHTS_AT: usize = 12;

/// The bones of an instance that a list needs: its largest bone and one. The largest can be the
/// matrix with only the place of the shape, which comes with the bones of each instance.
pub(crate) fn bones_needed(list: &[u8]) -> u32 {
    let entry = ENTRY_BYTES as usize;
    (0..list.len() / entry)
        .map(|i| {
            u32::from_le_bytes([list[i * entry], list[i * entry + 1], list[i * entry + 2], list[i * entry + 3]])
                .saturating_add(1)
        })
        .max()
        .unwrap_or(0)
}

/// The first entry of each vertex moved by `first`, for vertices of `stride` bytes.
pub(crate) fn moved_vertices(vertices: &[u8], stride: usize, first: u32) -> Vec<u8> {
    let mut out = vertices.to_vec();
    for vertex in out.chunks_exact_mut(stride) {
        let at: [u8; 4] = vertex[WEIGHTS_AT..WEIGHTS_AT + 4].try_into().expect("four bytes");
        let moved = f32::from_le_bytes(at) + first as f32;
        vertex[WEIGHTS_AT..WEIGHTS_AT + 4].copy_from_slice(&moved.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(first: f32, count: f32) -> Vec<u8> {
        let mut bytes = vec![0u8; 28];
        bytes[12..16].copy_from_slice(&first.to_le_bytes());
        bytes[16..20].copy_from_slice(&count.to_le_bytes());
        bytes
    }

    #[test]
    fn a_vertex_names_its_entries_after_the_move() {
        let vertices = [vertex(0.0, 6.0), vertex(6.0, 2.0)].concat();
        let moved = moved_vertices(&vertices, 28, 1000);
        let float = |at: usize| f32::from_le_bytes(moved[at..at + 4].try_into().unwrap());
        assert_eq!((float(12), float(16)), (1000.0, 6.0));
        assert_eq!((float(28 + 12), float(28 + 16)), (1006.0, 2.0));
    }

    #[test]
    fn the_largest_first_entry_is_exact_in_a_float() {
        // 2^24 entries is 128 MiB, the default limit of a storage binding: each whole number
        // up to there is exact in the float of the vertex.
        let last = (1u32 << 24) - 1;
        assert_eq!(last as f32 as u32, last);
    }

    #[test]
    fn a_list_needs_its_largest_bone_and_one() {
        assert_eq!(bones_needed(&[]), 0);
        let mut list = Vec::new();
        for (bone, weight) in [(2u32, 0.25f32), (6, 0.5), (0, 0.25)] {
            list.extend_from_slice(&bone.to_le_bytes());
            list.extend_from_slice(&weight.to_le_bytes());
        }
        assert_eq!(bones_needed(&list), 7);
    }
}
