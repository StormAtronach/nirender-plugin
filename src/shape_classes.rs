//! The engine's classes of shapes and of their geometry data, by their vtables: one home for
//! the checks that a kept address still holds a live object of these classes (W863, the
//! capture's prologue; W723, the destructor hooks).
//!
//! The lists are complete [V IDA, verdict 1266 f4]: a walk up from `NiGeometryData::dtor`
//! 0x6EF340 and `NiGeometry::dtor` 0x6F3DB0 through all their callers, then the data refs to
//! each function found, gives these 9 data vtables and 8 shape vtables. A destroyed shape holds
//! the vtable of `NiRefObject` 0x7469B8 (verdict 1266 f7), which is in no list.
//!
//! A freed block of the heap stays committed, so a read of a freed shape does not fault: the
//! vtable check is the check that tells a live shape from a freed one.

use crate::link::{DRAW_SHAPE, DRAW_STRIPS};
use crate::mem::rd;

/// The vtables of the geometry data classes, with their names [V IDA, `vtbl_sg_*`].
pub const DATA_VTABLES: [(usize, &str); 9] = [
    (0x750860, "NiTriShapeData"),
    (0x750960, "NiTriShapeDynamicData"),
    (0x7509B0, "NiTriStripsData"),
    (0x74FC90, "NiParticlesData"),
    (0x74FD90, "NiAutoNormalParticlesData"),
    (0x750448, "NiRotatingParticlesData"),
    (0x7501E0, "NiLinesData"),
    (0x750C84, "NiGeometryData"),
    (0x751268, "NiTriBasedGeomData"),
];

/// The vtables of the shape classes, with their names [V IDA].
pub const SHAPE_VTABLES: [(usize, &str); 8] = [
    (0x7508B0, "NiTriShape"),
    (0x74FCE8, "NiParticles"),
    (0x74FDE8, "NiAutoNormalParticles"),
    (0x7504A0, "NiRotatingParticles"),
    (0x750A00, "NiTriStrips"),
    (0x750220, "NiLines"),
    (0x750CC0, "NiTriBasedGeom"),
    (0x750EB8, "NiGeometry"),
];

/// The draw functions of the shape classes whose draws the table takes as shapes: a triangle
/// list and strips.
const DRAW_KINDS: [(usize, u32); 2] = [(0x7508B0, DRAW_SHAPE), (0x750A00, DRAW_STRIPS)];

/// True when `vtable` is the vtable of a shape class.
pub fn is_shape(vtable: usize) -> bool {
    SHAPE_VTABLES.iter().any(|&(known, _)| known == vtable)
}

/// True when `vtable` is the vtable of a geometry data class.
pub fn is_data(vtable: usize) -> bool {
    DATA_VTABLES.iter().any(|&(known, _)| known == vtable)
}

/// The kind of draw (`link::DRAW_SHAPE` or `DRAW_STRIPS`) of a shape with `vtable`, or
/// [`None`] for a class whose draw the table does not take as a shape.
pub fn draw_kind(vtable: usize) -> Option<u32> {
    DRAW_KINDS.iter().find(|&&(known, _)| known == vtable).map(|&(_, kind)| kind)
}

/// The protection bits of a page that a read can use (`PAGE_READONLY` to
/// `PAGE_EXECUTE_WRITECOPY`), and the bits that stop a read.
const READ_PROTECTIONS: u32 = 0x02 | 0x04 | 0x08 | 0x20 | 0x40 | 0x80;
const NO_READ_PROTECTIONS: u32 = 0x01 | 0x100;
const MEM_COMMIT: u32 = 0x1000;

/// True when the `bytes` bytes from `address` are on committed pages that a read can use: the
/// first and the last byte (an object of the engine is smaller than a page).
pub fn readable(address: usize, bytes: usize) -> bool {
    let page_reads = |at: usize| {
        // SAFETY: `page_state` takes any address.
        let state = unsafe { crate::overlay::page_state(at) };
        state.is_some_and(|(state, protect)| {
            state == MEM_COMMIT && protect & READ_PROTECTIONS != 0 && protect & NO_READ_PROTECTIONS == 0
        })
    };
    address != 0
        && bytes != 0
        && address
            .checked_add(bytes - 1)
            .is_some_and(|last| page_reads(address) && page_reads(last))
}

/// The word at `address` when it can be read, else [`None`].
pub fn word_at(address: usize) -> Option<usize> {
    // SAFETY: the page of the word is committed and readable.
    readable(address, 4).then(|| unsafe { rd::<usize>(address, 0) })
}

/// The vtable of the object at `address` when its first word can be read, else [`None`].
pub fn vtable_of(address: usize) -> Option<usize> {
    word_at(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two kinds of draw that the table takes come from shape classes of the list.
    #[test]
    fn the_draw_kinds_are_shape_classes() {
        for (vtable, _) in DRAW_KINDS {
            assert!(is_shape(vtable));
            assert!(!is_data(vtable));
        }
        assert_eq!(draw_kind(0x7508B0), Some(DRAW_SHAPE));
        assert_eq!(draw_kind(0x750A00), Some(DRAW_STRIPS));
        assert_eq!(draw_kind(0x74FCE8), None);
    }

    /// The vtable of a destroyed shape (`NiRefObject`) is in neither list.
    #[test]
    fn a_destroyed_shape_is_no_shape() {
        assert!(!is_shape(0x7469B8));
        assert!(!is_data(0x7469B8));
    }

    /// A block of the heap can be read; the address 0 and the first page cannot.
    #[test]
    fn a_block_of_the_heap_is_readable() {
        let block = vec![0u32; 64];
        assert!(readable(block.as_ptr() as usize, 256));
        assert!(!readable(0, 4));
        assert!(!readable(0x10, 4));
        assert!(vtable_of(0x10).is_none());
        assert_eq!(vtable_of(block.as_ptr() as usize), Some(0));
    }
}
