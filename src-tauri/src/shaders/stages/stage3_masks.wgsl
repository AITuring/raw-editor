// UX.7 Modular Pipeline — Stages 1–3 Cache Writer + Fused Stage 4 Entry
// Concatenated with `shader.wgsl` for single-tile preview renders.
// Writes the linear post-Stage-3 intermediate into `ping_pong_texture` (RGBA16Float)
// and evaluates Stage 4 in the same dispatch with exact f16 parity.

@group(1) @binding(0) var stage3_cache_out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn stage1_to_4_caching_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let out_dims = vec2<u32>(textureDimensions(output_texture));
    if (id.x >= out_dims.x || id.y >= out_dims.y) { return; }

    const REFERENCE_DIMENSION: f32 = 1080.0;
    let full_dims = vec2<f32>(textureDimensions(input_texture));
    let current_ref_dim = min(full_dims.x, full_dims.y);
    let scale = max(0.1, current_ref_dim / REFERENCE_DIMENSION);

    let absolute_coord = id.xy + vec2<u32>(adjustments.tile_offset_x, adjustments.tile_offset_y);
    let absolute_coord_i = vec2<i32>(absolute_coord);

    let stage3 = evaluate_stages_1_to_3(id, absolute_coord, absolute_coord_i, full_dims, scale);
    textureStore(stage3_cache_out, id.xy, stage3);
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
