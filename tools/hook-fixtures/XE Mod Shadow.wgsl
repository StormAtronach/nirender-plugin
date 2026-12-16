//! interface: mge-xe-core 2
// A fixture of the replay gate (W528 item 5, W874), not a mod. shadow_filter makes one compare of
// 2 x 2 texels (a harder edge than the built-in tent of 5 x 5 texels). Each function of the
// library is called; all but the compare have no effect on the picture.

fn shadow_filter(cascade: u32, uv: vec2f, depth: f32) -> f32 {
    let place = shadow_place(cascade, vec4f(0.0, 0.0, 0.0, 1.0));
    let still = 0.0 * (shadow_texel() + shadow_kernel() + shadow_normal_offset() + shadow_receiver_bias()
        + shadow_texel_size(cascade) + shadow_depth_range(cascade) + shadow_slice_end(cascade) + shadow_band() + place.z);
    return 1.0 - shadow_map_compare(cascade, uv, depth) + still;
}
