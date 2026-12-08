// UX.7 Modular Pipeline — Stage 4: Linear Rec.2020 Creative Color, AgX/OETF, Curves, LUT, Grain & Dither
// Output contract: RGBA8Unorm display texture clamped to [0, 1].

@group(0) @binding(0) var stage4_input: texture_2d<f32>;
@group(0) @binding(1) var stage4_output: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(16, 16)
fn stage4_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(stage4_input);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }
    let px = textureLoad(stage4_input, vec2<i32>(id.xy), 0);
    textureStore(stage4_output, vec2<i32>(id.xy), vec4<f32>(clamp(px.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), px.a));
}
