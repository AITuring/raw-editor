// UX.7 Modular Pipeline — Stage 2: Linear Exposure, Edge-Preserving Local Tone, Clarity, Dehaze & NR
// Intermediate contract: RGBA16Float linear working texture.

@group(0) @binding(0) var stage2_input: texture_2d<f32>;
@group(0) @binding(1) var stage2_output: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(16, 16)
fn stage2_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(stage2_input);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }
    let px = textureLoad(stage2_input, vec2<i32>(id.xy), 0);
    textureStore(stage2_output, vec2<i32>(id.xy), px);
}
