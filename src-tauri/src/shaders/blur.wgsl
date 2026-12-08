struct BlurParams {
    radius: u32,
    tile_offset_x: u32,
    tile_offset_y: u32,
    input_width: u32,
    input_height: u32,
    _pad1: u32,
    _pad2: u32,
    _pad3: u32,
}

@group(0) @binding(0) var input_texture: texture_2d<f32>;
@group(0) @binding(1) var output_texture: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> params: BlurParams;

const F16_MAX = 65504.0;
const BILATERAL_RANGE_SIGMA = 0.65;

fn gaussian(x: f32, sigma: f32) -> f32 {
    return exp(-(x * x) / (2.0 * sigma * sigma));
}

fn log_illumination(color: vec3<f32>) -> f32 {
    let luma = max(dot(color, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0);
    return log2(luma + 0.05);
}

@compute @workgroup_size(256, 1, 1)
fn horizontal_blur(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = vec2<i32>(textureDimensions(output_texture));
    if (id.x >= u32(dims.x)) {
        return;
    }

    let radius = i32(params.radius);
    let sigma = max(f32(radius) / 2.0, 0.5);

    let absolute_coord = vec2<u32>(id.x + params.tile_offset_x, id.y + params.tile_offset_y);
    let full_dims = vec2<i32>(textureDimensions(input_texture));

    let center_color = clamp(textureLoad(input_texture, absolute_coord, 0).rgb, vec3(0.0), vec3(F16_MAX));
    let center_log_luma = log_illumination(center_color);

    var total_color = vec3<f32>(0.0);
    var total_weight = 0.0;

    for (var offset = -radius; offset <= radius; offset = offset + 1) {
        let sample_x = clamp(i32(absolute_coord.x) + offset, 0, full_dims.x - 1);
        let sample_coord = vec2<i32>(sample_x, i32(absolute_coord.y));

        let sample_color = clamp(textureLoad(input_texture, vec2<u32>(sample_coord), 0).rgb, vec3(0.0), vec3(F16_MAX));
        let spatial_w = gaussian(f32(offset), sigma);
        let range_diff = log_illumination(sample_color) - center_log_luma;
        let range_w = gaussian(range_diff, BILATERAL_RANGE_SIGMA);
        let weight = spatial_w * range_w;

        total_color += sample_color * weight;
        total_weight += weight;
    }

    let final_color = total_color / max(total_weight, 1.0e-6);
    textureStore(output_texture, id.xy, vec4<f32>(final_color, 1.0));
}

@compute @workgroup_size(1, 256, 1)
fn vertical_blur(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.y >= params.input_height) {
        return;
    }

    let radius = i32(params.radius);
    let sigma = max(f32(radius) / 2.0, 0.5);

    let local_coord = vec2<i32>(id.xy);
    let max_y = i32(params.input_height) - 1;

    let center_color = clamp(textureLoad(input_texture, vec2<u32>(local_coord), 0).rgb, vec3(0.0), vec3(F16_MAX));
    let center_log_luma = log_illumination(center_color);

    var total_color = vec3<f32>(0.0);
    var total_weight = 0.0;

    for (var offset = -radius; offset <= radius; offset = offset + 1) {
        let sample_y = clamp(local_coord.y + offset, 0, max_y);
        let sample_coord = vec2<i32>(local_coord.x, sample_y);

        let sample_color = clamp(textureLoad(input_texture, vec2<u32>(sample_coord), 0).rgb, vec3(0.0), vec3(F16_MAX));
        let spatial_w = gaussian(f32(offset), sigma);
        let range_diff = log_illumination(sample_color) - center_log_luma;
        let range_w = gaussian(range_diff, BILATERAL_RANGE_SIGMA);
        let weight = spatial_w * range_w;

        total_color += sample_color * weight;
        total_weight += weight;
    }

    let final_color = total_color / max(total_weight, 1.0e-6);
    textureStore(output_texture, id.xy, vec4<f32>(final_color, 1.0));
}
