//! The hooks of the world shader: the functions that the shader calls and an extension's text
//! may define (`Extension::sky_shader`, `Extension::draw_shader`, a mod's file through them).
//! [`world_shader_source`](crate::world_shader_source) gives each hook that the text does not
//! define its default, after the text, from this one table.

/// A function of the world shader that the text of an extension may define.
pub(crate) struct Hook {
    pub name: &'static str,
    /// The parameters and the result, as the text must declare them.
    pub signature: &'static str,
    /// The body of the default, which changes nothing.
    pub default: &'static str,
}

impl Hook {
    /// The default function as WGSL.
    pub(crate) fn default_text(&self) -> String {
        format!("fn {}{} {{ {} }}\n", self.name, self.signature, self.default)
    }

    /// True when `text` defines the hook: it has `fn <name>(`.
    pub(crate) fn defined_in(&self, text: &str) -> bool {
        text.contains(&format!("fn {}(", self.name))
    }
}

/// The hooks of the world shader, with their defaults.
pub(crate) const HOOKS: [Hook; 9] = [
    // The sky: the position of a vertex of the sky, and the colour that the extension adds to it.
    Hook {
        name: "extension_sky_position",
        signature: "(position: vec3f) -> vec3f",
        default: "return position;",
    },
    Hook {
        name: "extension_sky_color",
        signature: "(direction: vec3f, pixel: vec2f) -> vec3f",
        default: "return vec3f(0.0);",
    },
    // A draw lit for each pixel: the colour of the pixel, and the fog at the end.
    Hook {
        name: "extension_shade",
        signature: "(in: VertexOut) -> vec4f",
        default: "return in.vertex_color;",
    },
    // The alpha of `extension_shade` before the light: read only where the text says that its light
    // keeps the alpha ([`crate::extension::SHADE_KEEPS_ALPHA_CONST`]).
    Hook {
        name: "extension_shade_alpha",
        signature: "(in: VertexOut) -> f32",
        default: "return in.vertex_color.a;",
    },
    Hook {
        name: "extension_finish",
        signature: "(color: vec3f, alpha: f32, clear: f32) -> vec4f",
        default: "return vec4f(fogged(color, clear), alpha);",
    },
    // A draw with no lights ([`crate::NO_LIGHTS_BIT`]) of an extension that makes no colour in the
    // vertex stage for it: the vertex stage's colour stays.
    Hook {
        name: "extension_no_lights_shade",
        signature: "(vertex_color: vec4f, color: vec4f) -> vec4f",
        default: "return color;",
    },
    // The clouds ([`crate::CLOUDS_HOOK_BIT`]): the colour of the vertex times the first texture.
    Hook {
        name: "extension_clouds_color",
        signature: "(p: CloudPixel) -> vec4f",
        default: "return p.color * cloud_texture(p.texcoords);",
    },
    // A particle ([`crate::PARTICLE_HOOK_BIT`]): the colour of the stages stays.
    Hook {
        name: "extension_particle_color",
        signature: "(p: ParticlePixel) -> vec4f",
        default: "return p.color;",
    },
    // The textures of a draw in this frame, for an extension that mixes the pictures of the frames:
    // xy how far each read moves, in pixels of the screen, and z what the read adds to the level of
    // detail. Zero changes nothing.
    Hook {
        name: "extension_texture_shift",
        signature: "(in: VertexOut) -> vec3f",
        default: "return vec3f(0.0);",
    },
];

/// The defaults of the hooks that `text` does not define, in the order of [`HOOKS`].
pub(crate) fn missing_defaults(text: &str) -> String {
    HOOKS
        .iter()
        .filter(|hook| !hook.defined_in(text))
        .map(Hook::default_text)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_without_hooks_gets_every_default_once() {
        let defaults = missing_defaults("");
        for hook in &HOOKS {
            assert_eq!(defaults.matches(&format!("fn {}(", hook.name)).count(), 1, "{}", hook.name);
        }
    }

    #[test]
    fn a_text_with_a_hook_keeps_its_own() {
        let own = "fn extension_shade(in: VertexOut) -> vec4f { return vec4f(1.0); }\n";
        let defaults = missing_defaults(own);
        assert!(!defaults.contains("fn extension_shade("));
        assert!(defaults.contains("fn extension_finish("));
    }
}
