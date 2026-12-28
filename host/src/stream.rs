//! The stream of the records: the facts of a shape as the records carry them ([`ShapeFacts`]),
//! and the state of the stream between the records ([`Stream`]).

use super::*;

/// The facts of the shape record in progress, or of the last one: what is the same for each
/// pass of its draw.
pub(crate) struct ShapeFacts {
    /// The geometry handle of the record.
    pub(crate) geometry: u32,
    pub(crate) fvf: u32,
    pub(crate) stride: u32,
    pub(crate) world: [f32; 16],
    /// The world matrix is relative to the origin of the scene.
    pub(crate) relative: bool,
    /// The `D3DMATERIAL8`: diffuse, ambient, specular, emissive with the alpha, then power.
    pub(crate) material: [f32; 17],
    /// `D3DRS_AMBIENT` of the draw.
    pub(crate) ambient: u32,
    /// The lights of the draw from their records: the key, then the `D3DLIGHT8`,
    /// [`STATE_LIGHT_SIZE`] bytes each.
    pub(crate) lights: Vec<u8>,
}

/// What the stream said before a draw.
pub(crate) struct Stream {
    pub(crate) view: [f32; 16],
    pub(crate) projection: [f32; 16],
    pub(crate) viewport: Option<([f32; 4], [f32; 2])>,
    pub(crate) back_buffer: bool,
    /// The origin of the relative matrices of the scene: its camera's exact position, when the
    /// plugin makes the camera relative.
    pub(crate) origin: Option<[f64; 3]>,
    /// The position of the scene's camera, for every camera (the scene record).
    pub(crate) position: [f64; 3],
    /// The frustum of the scene's camera: left, right, top, bottom, near, far (the scene
    /// record).
    pub(crate) frustum: [f32; 6],
    /// The player is in an interior cell, from the scene packet.
    pub(crate) interior: bool,
    /// The player's cell is like an exterior, from the scene packet ([`SCENE_LIKE_EXTERIOR`]).
    pub(crate) like_exterior: bool,
    /// The game hides the sky (the sky root is culled), from the scene packet: the world
    /// scene has no sky draw.
    pub(crate) sky_hidden: bool,
    /// The fog distances of the extension for the draws of the world, or [`None`].
    pub(crate) fog_range: Option<(f32, f32)>,
    /// The class of the object of the draws that follow: MGE_LINK_CLASS_* of its packet.
    pub(crate) object_class: u32,
    /// The sky values of the extension for the draw in progress, or [`None`].
    pub(crate) sky: Option<[[f32; 4]; 8]>,
    /// The frame's [`crate::FrameParameters::clouds`]: with `sky` values, a draw of the clouds
    /// gets [`crate::CLOUDS_HOOK_BIT`].
    pub(crate) clouds: bool,
    pub(crate) shape: ShapeFacts,
    /// The fog of the shape record in progress (flag 32): the colour, the start, the end
    /// and the range fog flag, as the render state of the game gets them from the fog
    /// property of the draw. [`None`] for a draw without fog.
    pub(crate) shape_fog: Option<[u32; 4]>,
    /// The fog of the last shape record that had one: the fog states of the device of the
    /// game stay as the last draw with fog set them.
    pub(crate) fog: [u32; 4],
    /// The bones of the skinned shape in progress in the bones of the frame: the first and
    /// the number, or [`None`] for a draw that is not skinned.
    pub(crate) shape_bones: Option<(u32, u32)>,
    /// The shape in progress cannot change the picture (`material::draw_keeps_picture`), set
    /// by `draw_shape` for its passes only.
    pub(crate) shape_keeps: bool,
    /// The shape record in progress is a draw of the engine's main sorted queue (flag
    /// 0x800).
    pub(crate) shape_queued: bool,
    /// The head of the stream says that the world camera's Click marks the end of the sky's
    /// walk ([`EVENT_WORLD_WALK`], bit 2 of its fourth word): the world starts at that event,
    /// never at a draw. Without it (the plugin did not get MWSE's override), the plan finds
    /// the start from the draws (`Plan::world_draw`).
    pub(crate) world_walk: bool,
    /// The head of the stream says that the end of the flush of the engine's main sorted
    /// queue comes as [`EVENT_QUEUE_FLUSHED`] (bit 8 of its fourth word): the sorted blends go
    /// there. Without it (MWSE refused the event), the plan places them at the ends of the
    /// scenes.
    pub(crate) queue_flush: bool,
    /// The head of the stream says that the game's environment map stages take the lit colour
    /// (bit 128 of its fourth word, the Morrowind Code Patch's hook; [`material::derive`]).
    pub(crate) envmap_lit: bool,
    /// The head of the stream says that a map tile's copy waits for the frame's other work
    /// ([`crate::stream_format::HEADER_TILES_IN_FRAME`]). Without it (an older capture) the plugin
    /// counts on a flush at each copy.
    pub(crate) tiles_in_frame: bool,
    /// The scene in progress has the flag [`SCENE_WIREFRAME`].
    pub(crate) wireframe: bool,
}

impl Stream {
    /// The data of one pass of the shape in progress for the shader.
    pub(crate) fn draw_data(
        &self,
        derived: &material::Derived,
        pass: &Pass,
        counts: &mut Counts,
        frame_lights: &mut Vec<LightData>,
    ) -> DrawData {
        let shape = &self.shape;
        let mut data = DrawData::zeroed();
        let fvf = shape.fvf;
        // The world matrix is relative to the camera when the scene has an origin and the
        // record says so. Then the camera is at 0.
        let relative = self.origin.filter(|_| shape.relative);
        data.world[0] = shape.world;
        data.view = self.view;
        if relative.is_some() {
            data.view[12] = 0.0;
            data.view[13] = 0.0;
            data.view[14] = 0.0;
        }
        data.projection = crate::depth::gpu_projection(&self.projection);
        if let Some((rectangle, _)) = self.viewport {
            data.pixel = [1.0 / rectangle[2].max(1.0), -1.0 / rectangle[3].max(1.0), 0.0, 0.0];
        }

        let material = &shape.material;
        data.material_diffuse = material[0..4].try_into().unwrap();
        data.material_ambient = material[4..8].try_into().unwrap();
        data.material_emissive = material[12..16].try_into().unwrap();
        // An emissive-only draw has a black ambient and no light (`Derived::no_lights`).
        data.scene_ambient = if derived.no_lights {
            [0.0, 0.0, 0.0, 1.0]
        } else {
            color(known(shape.ambient, 0))
        };
        // The fog of the draw: the colour, the start, the end, the range fog flag.
        if let (true, Some(fog)) = (derived.fog, self.shape_fog) {
            data.fog_color = color(fog[0]);
            data.fog = [
                f32::from_bits(fog[1]),
                f32::from_bits(fog[2]),
                1.0,
                (fog[3] != 0) as u32 as f32,
            ];
            // `fog_range` is set for a draw of the world views (the scene kind), and empty for
            // any other draw. A draw with `Draw::fog_view` takes its range later, in
            // `Player::issue`. A shape with a fog property of its own keeps its range, as it
            // does in the table (`draw_fog` of the shader).
            if let (Some((start, end)), None) = (self.fog_range, derived.own_fog) {
                data.fog[0] = start;
                data.fog[1] = end;
                // The fog of the extension is on the distance from the camera, as the fog
                // of what the extension draws: the two do not change with the direction
                // of the camera.
                data.fog[3] = 1.0;
            }
        }
        // D3DRS_TEXTUREFACTOR: white, the value of a new texture stage of the game. The field
        // is NiDX8TextureStage::extraBlendColorArgument (+0x8C). Its writes: the stage ctor
        // 0x6C1930 (white, at 0x6C19E6) and NiDX8TexturePass::resetForNewFrame (0, at
        // 0x6B31B6); updateRenderer 0x6C1B00 sends it at 0x6C1D84. No stage of the game reads
        // it: the blend tables of initAlphaStateTemplates 0x6B90E0 have no argument 3
        // (D3DTA_TFACTOR) and no operation 14 (D3DTOP_BLENDFACTORALPHA); the plugin's test
        // `blend_templates_never_read_the_texture_factor` keeps this. No NIF field sets it.
        // So no stage of a derived state has the factor as an argument or as its blend.
        data.texture_factor = [1.0; 4];
        if let Some(sky) = self.sky {
            data.extension = sky;
            data.counts[3] |= sky_bits(self.object_class, self.clouds);
        }

        let has_color = fvf & 0x40 != 0;
        data.flags = [derived.lighting as u32, (fvf & 0x10 != 0) as u32, has_color as u32, 0];
        let alpha_test = pass.alpha_test.unwrap_or(derived.alpha_test);
        let [diffuse_source, emissive_source, ambient_source] = derived.vertex_sources(has_color);
        data.more = [
            diffuse_source,
            emissive_source,
            if alpha_test[0] != 0 { alpha_test[1] } else { 0 },
            alpha_test[2],
        ];

        let lights = if derived.no_lights {
            0
        } else {
            shape.lights.len() / STATE_LIGHT_SIZE
        };
        counts.most_lights = counts.most_lights.max(lights as u32);
        data.light_range = [
            frame_lights.len() as u32,
            lights as u32,
            0,
            flat_shading_bit(derived)
                | adds_bit(pass.blend)
                | sky_draw_bit(self.object_class)
                | weather_draw_bit(self.object_class)
                | stencil_test_bit(derived.stencil),
        ];
        data.counts[0] = lights as u32;
        if let Some((first, _)) = self.shape_bones {
            // A skinned shape: the vertex blend reads four bones of the palette of the frame, or
            // each influence of a shape that the game skins in software.
            data.flags[3] = if shape.fvf & FVF_INFLUENCES != 0 { 5 } else { 4 };
            data.light_range[2] = first;
        }
        for light in shape.lights.chunks_exact(STATE_LIGHT_SIZE).take(lights) {
            // The `D3DLIGHT8` after the key.
            frame_lights.push(light_data(&light[4..], relative));
        }

        let mut stages = 0;
        while stages < STAGES {
            let stage = &pass.stages[stages];
            if stage.color[0] == 1 {
                break;
            }
            // The coordinate index has the way to generate it in its high word (1 to 3
            // from a vector of camera space, as Direct3D; 5 to 7 from the same vector of
            // the world, for the effects of the retained table). The transform flags are
            // the number of parts, and 256 for a projected coordinate.
            let (coordinate, transform) = (stage.coordinate, stage.transform);
            if coordinate >> 16 != 0 || transform != 0 {
                counts.coordinate_work += 1;
            }
            // The result argument of a stage is D3DTA_CURRENT (1).
            *data.stage_mut(stages) = StageData {
                color: [stage.color[0], stage.color[1], stage.color[2], 1],
                alpha: [stage.alpha[0], stage.alpha[1], stage.alpha[2], 0],
                coordinate: [
                    coordinate >> 16 & 7,
                    coordinate & 3,
                    transform & 7,
                    (transform & 256 != 0) as u32,
                ],
                bump: [stage.bump[0], stage.bump[1], stage.bump[2], stage.bump[3]],
                luminance: [stage.bump[4], stage.bump[5], 0.0, 0.0],
                slots: [0; 4],
            };
            *data.texture_transform_mut(stages) = stage.texture_transform;
            stages += 1;
        }
        // Stage 0 with a sky BILERP map and the area read (W632's `sky_map_filter`): the bit of the
        // read (`sky_map_read`).
        if pass.area_read && stages > 0 {
            data.counts[3] |= crate::AREA_READ_BIT;
        }
        data.counts[1] = stages as u32;
        data.counts[2] = ambient_source;
        data
    }
}

/// The bits of `counts.w` of a sky draw with the sky values of the extension. The class of the
/// draw names the part of the sky: a mod's mesh with or without a texture does not change it.
/// [`crate::draw_bits::SKY_DOME_BIT`] the dome, [`crate::draw_bits::MOON_SHADOW_BIT`] the shadow of
/// a moon, and [`crate::CLOUDS_HOOK_BIT`] the clouds when the
/// extension has a colour function for them (`clouds`, [`crate::FrameParameters::clouds`]).
fn sky_bits(class: u32, clouds: bool) -> u32 {
    match class {
        engine::scene::CLASS_SKY_DOME => crate::draw_bits::SKY_DOME_BIT,
        engine::scene::CLASS_SKY_MOON_SHADOW => crate::draw_bits::MOON_SHADOW_BIT,
        engine::scene::CLASS_SKY_CLOUDS if clouds => crate::CLOUDS_HOOK_BIT,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::scene::{CLASS_SKY_CLOUDS, CLASS_SKY_DOME, CLASS_SKY_MOON_SHADOW};

    /// Only the clouds take the clouds bit, and only when the extension has their function; the
    /// dome and the shadow of a moon keep their bits either way.
    #[test]
    fn the_clouds_bit_needs_the_class_and_the_function() {
        assert_eq!(sky_bits(CLASS_SKY_CLOUDS, true), crate::CLOUDS_HOOK_BIT);
        assert_eq!(sky_bits(CLASS_SKY_CLOUDS, false), 0);
        for clouds in [false, true] {
            assert_eq!(sky_bits(CLASS_SKY_DOME, clouds), 4);
            assert_eq!(sky_bits(CLASS_SKY_MOON_SHADOW, clouds), 8);
            for class in [0, 2, 4, 5, 7, 8, 10] {
                assert_eq!(sky_bits(class, clouds), 0, "class {class}");
            }
        }
    }
}
