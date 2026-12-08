// UX.7 Modular Pipeline — Stage 3: Local Mask Compositing & Per-Mask Adjustments
// Intermediate contract: RGBA16Float linear working texture.

@group(0) @binding(0) var stage3_input: texture_2d<f32>;
@group(0) @binding(1) var stage3_output: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(16, 16)
fn stage3_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(stage3_input);
    if (id.x >= dims.x || id.y >= dims.y) {
        return;
    }
    let px = textureLoad(stage3_input, vec2<i32>(id.xy), 0);
    textureStore(stage3_output, vec2<i32>(id.xy), px);
}
