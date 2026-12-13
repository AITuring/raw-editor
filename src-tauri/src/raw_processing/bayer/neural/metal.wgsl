// One work item per sensor site. Both layers are evaluated in registers;
// intermediate feature maps are never materialized for the entire image.
struct Model {
    stride: u32,
    rows: u32,
    shot: f32,
    read_variance: f32,
    weights: array<vec4<f32>, 162>,
    halo: u32,
}
@group(0) @binding(0) var<storage, read> mosaic: array<f32>;
@group(0) @binding(1) var<storage, read_write> correction: array<f32>;
@group(0) @binding(2) var<uniform> model: Model;

fn activate(v: vec4<f32>) -> vec4<f32> {
    let x = clamp(v, vec4(-3.0), vec4(3.0));
    let x2 = x * x;
    return x * (27.0 + x2) / (27.0 + 9.0 * x2);
}

@compute @workgroup_size(16, 8)
fn predict(@builtin(global_invocation_id) id: vec3<u32>) {
    let width = model.stride;
    if (id.x >= width || id.y >= model.rows) { return; }
    let dst = id.y * width + id.x;
    let halo = model.halo;
    if (id.x < halo || id.x + halo >= width) {
        correction[dst] = 0.0;
        return;
    }

    // Four or eight rows of context on either side. Every access stays on the
    // center's Bayer phase, including for sensors with odd active offsets.
    let i = dst + halo * width;
    let center = mosaic[i];
    let up = i - 2u * width;
    let down = i + 2u * width;
    let sum = mosaic[up - 2u] + mosaic[up] + mosaic[up + 2u]
            + mosaic[i - 2u] + center + mosaic[i + 2u]
            + mosaic[down - 2u] + mosaic[down] + mosaic[down + 2u];
    let sigma = sqrt(model.read_variance + model.shot * clamp(sum / 9.0, 0.0, 1.0));

    var a = vec4(0.0);
    var b = vec4(0.0);
    var c = vec4(0.0);
    var d = vec4(0.0);
    var k = 0u;
    for (var y = 0u; y < 5u; y++) {
        let row = i - 4u * width - 4u + y * 2u * width;
        for (var x = 0u; x < 5u; x++) {
            if (y == 2u && x == 2u) { continue; }
            let v = clamp((mosaic[row + 2u * x] - center) / sigma, -6.0, 6.0);
            a += v * model.weights[k];
            b += v * model.weights[k + 1u];
            c += v * model.weights[k + 2u];
            d += v * model.weights[k + 3u];
            k += 4u;
        }
    }
    if (halo == 8u) {
        for (var y = 0u; y < 3u; y++) {
            for (var x = 0u; x < 3u; x++) {
                if (y == 1u && x == 1u) { continue; }
                let start = dst - 8u + y * 6u * width + x * 6u;
                var pooled = 0.0;
                for (var j = 0u; j < 3u; j++) {
                    let q = start + j * 2u * width;
                    pooled += (mosaic[q] - center) + (mosaic[q + 2u] - center) + (mosaic[q + 4u] - center);
                }
                let v = clamp(pooled / (9.0 * sigma), -6.0, 6.0);
                a += v * model.weights[k];
                b += v * model.weights[k + 1u];
                c += v * model.weights[k + 2u];
                d += v * model.weights[k + 3u];
                k += 4u;
            }
        }
    }
    let hidden = array(activate(a), activate(b), activate(c), activate(d));
    var p = vec4(0.0);
    var q = vec4(0.0);
    for (var j = 0u; j < 16u; j++) {
        let v = hidden[j / 4u][j % 4u];
        p += v * model.weights[k + j * 2u];
        q += v * model.weights[k + 1u + j * 2u];
    }
    let residual = dot(activate(p), model.weights[k + 32u]) + dot(activate(q), model.weights[k + 33u]);
    correction[dst] = sigma * clamp(residual, -2.5, 2.5);
}
