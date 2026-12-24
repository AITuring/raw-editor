// UX.7 Modular Pipeline — Stage 4 Fast-Path Creative Color, Tonemapper, Curves, LUT, Grain & Dither
// Concatenated with `shader.wgsl` for single-tile preview renders when Stages 1–3 are clean.
// Reads the cached RGBA16Float post-Stage-3 texture (`ping_pong_texture`), skipping all blur/flare
// passes and Stages 1–3 shading.

@group(1) @binding(0) var stage3_cache_in: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn stage4_cached_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let out_dims = vec2<u32>(textureDimensions(output_texture));
    if (id.x >= out_dims.x || id.y >= out_dims.y) { return; }

    const REFERENCE_DIMENSION: f32 = 1080.0;
    let full_dims = vec2<f32>(textureDimensions(input_texture));
    let current_ref_dim = min(full_dims.x, full_dims.y);
    let scale = max(0.1, current_ref_dim / REFERENCE_DIMENSION);

    let absolute_coord = id.xy + vec2<u32>(adjustments.tile_offset_x, adjustments.tile_offset_y);
    let absolute_coord_i = vec2<i32>(absolute_coord);

    let stage3 = textureLoad(stage3_cache_in, vec2<i32>(id.xy), 0);
    evaluate_stage_4_display(
        stage3.rgb,
        stage3.a,
        id,
        absolute_coord,
        absolute_coord_i,
        full_dims,
        scale,
    );
}
