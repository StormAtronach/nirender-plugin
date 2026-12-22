//! The shapes that the extension took ([`Extension::hold`]): how one is made and where it draws,
//! the same for a shape of the stream ([`Player::hold_shape`]) and an instance of the retained
//! table.

use crate::*;

/// The geometry of a held shape in the renderer's buffers ([`HeldDraw`] has the fields).
pub(crate) struct HeldGeometry {
    pub(crate) vertices: Rc<wgpu::Buffer>,
    pub(crate) base_vertex: i32,
    pub(crate) indexes: Rc<wgpu::Buffer>,
    pub(crate) layout: VertexLayout,
    /// Strips, else a list.
    pub(crate) strips: bool,
    pub(crate) parts: Vec<(u32, u32)>,
}

/// Where a held shape draws.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HeldPlace {
    /// At its place in the engine's sorted queue: it waits for the flush. A shape with a stencil
    /// test of its own waits too, since a blended mask before it can be in the queue.
    Queue,
    /// Here, in the order of the game's draws.
    Here,
    /// With the others at the end of the world scene.
    End,
}

impl HeldPlace {
    /// The place of a shape that the engine queued or not, by the answer of the extension
    /// ([`Extension::held_in_order`]).
    fn of(in_order: bool, queued: bool) -> HeldPlace {
        match (in_order, queued) {
            (true, true) => HeldPlace::Queue,
            (true, false) => HeldPlace::Here,
            (false, _) => HeldPlace::End,
        }
    }
}

impl Player {
    /// The held shape with these facts, from the values of its first pass: `data` with the
    /// origin and the lights that it has, the material `m` and what the renderer derived of it.
    pub(crate) fn held_draw(
        &self,
        facts: DrawFacts,
        geometry: HeldGeometry,
        m: &material::Material,
        derived: &material::Derived,
        data: DrawData,
        (origin, lights): (Option<[f64; 3]>, Vec<LightData>),
    ) -> HeldDraw {
        HeldDraw {
            facts,
            vertices: geometry.vertices,
            base_vertex: geometry.base_vertex,
            indexes: geometry.indexes,
            maps: self.renderer.held_maps(m, geometry.layout.coordinates.len() as u32),
            layout: geometry.layout,
            topology: if geometry.strips {
                wgpu::PrimitiveTopology::TriangleStrip
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            parts: geometry.parts,
            data,
            origin,
            lights,
            depth: [
                (derived.depth[0] != 0) as u32,
                (derived.depth[1] != 0) as u32,
                derived.depth[2],
            ],
            cull: derived.cull,
            stencil: derived.stencil,
        }
    }

    /// Where `held` draws. `queued`: the engine put it into its sorted queue. `sorts`: it is a
    /// blend that the engine sorts, for the count of those that draw at the end of the world
    /// scene.
    pub(crate) fn place_of_held(&mut self, held: &HeldDraw, queued: bool, sorts: bool) -> HeldPlace {
        let in_order = self
            .extension
            .as_mut()
            .is_some_and(|extension| extension.held_in_order(held, queued));
        let place = HeldPlace::of(in_order, queued);
        self.renderer.counts.held += 1;
        self.renderer.counts.held_sorted_fallback += (place == HeldPlace::End && sorts) as u64;
        place
    }
}

#[cfg(test)]
mod tests {
    use super::HeldPlace;

    /// One rule for the stream and the table: a shape that the extension wants in order waits
    /// for the flush when the engine queued it, and draws here when not; the others draw at the
    /// end of the world scene.
    #[test]
    fn a_held_shape_has_one_of_three_places() {
        assert_eq!(HeldPlace::of(true, true), HeldPlace::Queue);
        assert_eq!(HeldPlace::of(true, false), HeldPlace::Here);
        assert_eq!(HeldPlace::of(false, true), HeldPlace::End);
        assert_eq!(HeldPlace::of(false, false), HeldPlace::End);
    }
}
