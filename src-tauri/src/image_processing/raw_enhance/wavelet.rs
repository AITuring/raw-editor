//! Two undecimated à trous bands, using the same pre-sharpening luma
//! samples as the V10 filter. No decimation or image-sized work planes.

pub(super) struct Neighborhood {
    pub low: f32,
    pub noise: f32,
    pub variance: f32,
    pub line: f32,
    pub sharpening: f32,
    pub grain_weight: f32,
    pub fine_gain: f32,
    pub adaptive: bool,
    pub preserve_texture: bool,
}

#[inline]
pub(super) fn correction(src: &[f32], i: usize, row: usize, neighborhood: Neighborhood) -> f32 {
    let Neighborhood {
        low,
        noise,
        variance,
        line,
        sharpening,
        grain_weight,
        fine_gain,
        adaptive,
        preserve_texture,
    } = neighborhood;
    // First level is the existing 3x3 binomial low-pass. The second
    // level uses the same separable kernel with a spacing of two.
    let horiz = |j: usize| src[j - 3] + 2. * src[j] + src[j + 3];
    let blur = |j: usize| (horiz(j - row) + 2. * horiz(j) + horiz(j + row)) * (1. / 16.);
    let dy = 2 * row;
    let l = blur(i - 6);
    let r = blur(i + 6);
    let u = blur(i - dy);
    let d = blur(i + dy);
    let nw = blur(i - dy - 6);
    let ne = blur(i - dy + 6);
    let sw = blur(i + dy - 6);
    let se = blur(i + dy + 6);
    let base = (nw + ne + sw + se + 2. * (l + r + u + d) + 4. * low) * (1. / 16.);
    let fine = src[i] - low;
    let middle = low - base;

    // A line can run along either axis or diagonal. Directional support
    // must persist after the first smoothing stage. Isolated spikes do not.
    let cost = |a: f32, b: f32| (a - low).powi(2) + (b - low).powi(2);
    let across = cost(l, r)
        .max(cost(u, d))
        .max(0.5 * cost(nw, se).max(cost(ne, sw)));
    let along = cost(l, r)
        .min(cost(u, d))
        .min(0.5 * cost(nw, se).min(cost(ne, sw)));
    let structure = ((across - 2.5 * along) / (across + 0.6 * noise)).clamp(0., 1.);
    let coherent = structure.max(line);
    let same_sign = (fine * middle).max(0.);
    let persistent = same_sign / (same_sign + 0.2 * noise);
    // Attenuate weak, unsupported coefficients, especially at the finest
    // level. Reconstruct only bounded detail, without sharpening a step.
    let weak = (1. - coherent) * (1. - persistent);
    let denoise = weak
        * (0.10 * fine / (1. + fine * fine / (3. * noise))
            + 0.04 * middle / (1. + middle * middle / noise));
    let rolloff = 1. / (1. + across / (12. * noise));
    let signal = base.max(0.) / (base.abs() + 0.025);
    // Limit extra mid-band contrast both in deep shadows and above
    // the midtones. The second term counters the V10 sharpening ring.
    let confidence = 1. / (1. + (base.max(0.) / 0.24).powi(2));
    let texture = 0.75 * structure + 0.25 * persistent;
    let boost = sharpening.clamp(0., 0.5);
    let restore = boost
        * rolloff
        * texture
        * (0.25 + 6.4 * signal * confidence)
        * (middle + 0.15 * fine * persistent);
    let edge = across / (across + 8. * noise);
    let ring = (src[i - 6] + src[i + 6] + src[i - dy] + src[i + dy]) * 0.25;
    let band = (low - ring) - 0.6 * middle;
    // In a locally uncorrelated patch the mean squared first difference
    // approaches twice the sample variance. Avoid re-amplifying this band.
    let mut differences = 0.;
    let top = i - 2 * row - 6;
    for y in 0..5 {
        for x in 0..4 {
            let j = top + y * row + x * 3;
            let k = top + x * row + y * 3;
            differences += (src[j] - src[j + 3]).powi(2) + (src[k] - src[k + row]).powi(2);
        }
    }
    let difference_ratio = differences / (40. * (variance + 0.01 * noise));
    let random = ((difference_ratio - 1.5) * 2.).clamp(0., 1.);
    let detail = restore * (1. - edge) + boost * (0.55 * band * (1. - edge) - 0.46 * edge * middle);
    let original = (1. - random) * detail
        - denoise
        - random * (0.16 * fine + 0.14 * middle) / (1. + variance / (4. * noise));
    if grain_weight == 0. {
        return original;
    }

    // Estimate direction over the low-pass neighborhood. Gradients across
    // adjacent parallel chords agree on a weak stroke, unlike a blotch.
    let gx = [ne - nw, r - l, se - sw];
    let gy = [sw - nw, d - u, se - ne];
    let agreement = |g: [f32; 3]| {
        let inner = g[1] * (g[0] + g[2]);
        let energy = g[0] * g[0] + 2. * g[1] * g[1] + g[2] * g[2];
        (2. * inner, energy)
    };
    let (ax, ex) = agreement(gx);
    let (ay, ey) = agreement(gy);
    let aligned = ((ax + ay) / (ex + ey + 0.12 * noise)).clamp(0., 1.);
    let strength = variance / noise;
    let support = aligned.max(0.6 * line);
    let signal = base.max(0.);
    let dark = 1. / (1. + (signal / 0.028).powi(2));
    // E[(a-b)^2] = 2 var (1-rho) for a locally stationary signal.
    // Use this estimate to distinguish white noise from softer clusters.
    let correlation = 1. - 0.5 * difference_ratio;
    let soft = ((correlation - 0.30) * 3.6).clamp(0., 1.);
    let spread = 1. / (1. + (strength / 2.).powi(2));
    let flat = (1. - support) * spread;
    let clump = middle / (1. + middle * middle / (1.5 * noise));
    let smooth = flat * (dark * 0.24 * fine + (0.40 + 0.46 * dark) * soft * clump);
    // In correlated patches with usable signal, recover only the fine
    // residual. Both this and the directional term honor zero sharpening.
    let bandpass = fine - 0.24 * middle;
    let texture =
        soft * (1. - dark) * (1. - random) * (strength * 1.8).min(1.) * (1. - 0.45 * support);
    let restore =
        boost * spread * (1. - edge) * (fine_gain * texture * bandpass + 0.24 * support * middle);
    let result = original + grain_weight * (restore - smooth - 0.10 * random * flat * fine);
    if !adaptive {
        return result;
    }

    // At high ISO a coherent ridge survives a change of scale and
    // agrees across parallel chords. Protect it even when the local
    // variance is small. Attenuate unsupported mid-band clusters first.
    let ridge = aligned.max(structure * persistent);
    let independent = ((difference_ratio - 1.14) * 3.).clamp(0., 1.);
    let noisy = ((strength - 0.34) * 2.8).clamp(0., 1.);
    let clean = noisy * (1. - 0.65 * ridge) * independent * (0.05 * middle + 0.095 * fine);
    let reinforce = boost * (1. - noisy) * (0.42 * fine + 0.37 * middle) * (1. - 0.55 * ridge);
    let filtered = result + grain_weight * spread * (1. - edge) * (reinforce - clean);
    if !preserve_texture || boost == 0. {
        return filtered;
    }

    // Reconstruct the band lost between the CFA estimator and the luminance
    // filter. Favor gradients that agree on parallel chords and coefficients
    // of matching sign at both scales. Never boost independent grain, hard
    // steps or highlights. The response follows the user's sharpening.
    let coherence = ridge.max(soft * (0.35 + 0.65 * persistent));
    let evidence = strength / (strength + 0.22) * (1. - random);
    let gain = grain_weight * boost * evidence * (1. - edge) * confidence;
    let residual = (1.5 * middle + 0.65 * fine * persistent) * (0.30 + 0.70 * coherence);
    filtered + gain * residual / (1. + residual * residual / (5. * noise))
}
