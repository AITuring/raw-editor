//! Separate a coarse luminance island from a supported edge or ridge.
//! Reuse the immutable V17 horizontal sums; no image-sized detail buffer.
pub(super) struct Band {
    pub offsets: [f32; 4],
    pub mean: f32,
    pub local: f32,
    pub noise: f32,
    pub ratio: f32,
    pub sharpening: f32,
}

// Coherence in the *surrounding* eight means, excluding the center.
// A single bright or dark island gives no evidence on the parallel chords.
#[inline]
fn agreement(center: f32, a: f32, b: f32, noise: f32) -> f32 {
    let signal = 2. * center * (a + b);
    let power = 2. * center * center + a * a + b * b;
    (signal / (power + 0.28 * noise)).clamp(0., 1.)
}

// Corroborate an intermediate-scale ridge on both sides, along
// the putative stroke. Test the center separately to reject impulses.
#[inline]
fn stroke(src: &[f32], i: usize, along: usize, across: usize, noise: f32) -> f32 {
    let residual = |j: usize| src[j] - 0.5 * (src[j - across] + src[j + across]);
    let a = (residual(i - along) + residual(i - 2 * along) + residual(i - 3 * along)) / 3.;
    let b = (residual(i + along) + residual(i + 2 * along) + residual(i + 3 * along)) / 3.;
    let center = residual(i);
    if a * b <= 0. || a * center <= 0. {
        return 0.;
    }
    let shared = a.abs().min(b.abs()).min(center.abs());
    let v = shared * shared;
    let unshared = (a - b).powi(2) + (center - 0.5 * (a + b)).powi(2);
    let gate = v / (v + 0.35 * unshared + 0.18 * noise);
    shared.copysign(center) * gate / (1. + v / (4. * noise))
}

#[inline]
pub(super) fn correction(src: &[f32], i: usize, row: usize, band: Band) -> f32 {
    let Band {
        offsets: [l, r, u, d],
        mean,
        local,
        noise,
        ratio,
        sharpening,
    } = band;
    if !(0.0..0.24).contains(&mean) || ratio >= 8. {
        return 0.;
    }
    let corner = |center: usize| {
        let mut total = 0.;
        for k in 0..5 {
            total += src[center + k * row - 2 * row + 1];
        }
        mean - 0.04 * total
    };
    let [nw, ne, sw, se] = [
        i - 4 * row - 12,
        i - 4 * row + 12,
        i + 4 * row - 12,
        i + 4 * row + 12,
    ]
    .map(corner);
    let slope =
        agreement(l - r, nw - ne, sw - se, noise).max(agreement(u - d, nw - sw, ne - se, noise));
    // Signed second differences also protect a thin stroke centered on a
    // local extremum, where the first derivative vanishes.
    let ridge = agreement(l + r, nw + ne - 2. * u, sw + se - 2. * d, noise).max(agreement(
        u + d,
        nw + sw - 2. * l,
        ne + se - 2. * r,
        noise,
    ));
    let coherent = slope.max(ridge);
    let broad = 0.25 * (l + r + u + d);
    let middle = local - mean;
    let power = l * l + r * r + u * u + d * d;
    // The ratio approaches one if the center differs from its neighbors
    // in every direction, and is zero on an affine ramp.
    let island = 4. * broad * broad / (power + 0.12 * noise);
    // A weak fluctuation in an otherwise flat patch is cheap to keep.
    // Removing every such fluctuation leaves sparse, prominent clusters.
    let peak = broad * broad / (broad * broad + 0.12 * noise);
    let spread = 1. / (1. + power / (12. * noise) + 0.2 * ratio * ratio);
    let clump = (1. - coherent) * spread * island * peak;
    let damp = clump * (0.37 * broad + 0.17 * middle);
    let signal = mean * mean / (mean * mean + 3. * noise);
    let rolloff = (1. - ratio / 8.) / (1. + power / (16. * noise));
    let gain = sharpening.clamp(0., 0.5) * signal * rolloff;
    // Favor gradients which continue across independent parallel chords.
    let detail = 0.32 * broad + 0.78 * middle;
    // A central impulse alone has no surrounding support. Roll off the
    // recovery smoothly as the energy of the eight-pixel span vanishes.
    let evidence = power / (power + 0.025 * noise);
    let restore =
        gain * evidence * (0.6 + 0.4 * coherent) * detail / (1. + detail * detail / (4. * noise));
    let fine = src[i] - local;
    let fine_weight = signal * noise / (noise + 0.000006) * power / (power + 0.12 * noise);
    let texture = gain * fine_weight * (0.62 + 0.68 * coherent) * fine / (1. + fine * fine / noise);
    // Estimate shadow level from the neighborhood so a bright grain
    // cannot exempt itself from the read-noise correction.
    let dark = 1. / (1. + ((mean - 0.75 * broad) / 0.010).powi(2));
    let floor = dark * (1. - 0.25 * coherent) / (1. + power / (28. * noise))
        * (0.38 * fine + 0.36 * middle + 0.29 * broad)
        * power
        / (power + 0.1 * noise);
    if sharpening <= 0. {
        return (-damp - floor) * (1. - mean / 0.24) * (1. - ratio / 8.);
    }
    let x = stroke(src, i, 3, row * 2, noise);
    let y = stroke(src, i, row, 6, noise);
    let ridge = if x.abs() == y.abs() {
        0.5 * (x + y)
    } else if x.abs() > y.abs() {
        x
    } else {
        y
    };
    let lines = sharpening.clamp(0., 0.5) * 1.9 * ridge * signal;
    (restore + texture + lines - damp - floor) * (1. - mean / 0.24) * (1. - ratio / 8.)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A 5x5 mean differs from its neighbors by the same amount at the
    // center of an isolated spot and along a continuous stroke.
    fn response(chords: [f32; 4], corners: [f32; 4], sharpening: f32) -> f32 {
        let mut src = vec![0.; 3 * 13 * 13];
        let i = 3 * (6 * 13 + 6);
        src[i] = 0.043;
        for (k, residual) in corners.into_iter().enumerate() {
            let x = 2 + 8 * (k % 2);
            let y = 2 + 8 * (k / 2);
            for yy in y - 2..=y + 2 {
                src[3 * (yy * 13 + x) + 1] = 5. * (0.04 - residual);
            }
        }
        correction(
            &src,
            i,
            39,
            Band {
                offsets: chords,
                mean: 0.04,
                local: 0.042,
                noise: 0.00002,
                ratio: 0.4,
                sharpening,
            },
        )
    }

    #[test]
    fn v18_distinguishes_a_clump_from_a_persistent_ridge() {
        let d = 0.004;
        let spot = response([d; 4], [d; 4], 0.35);
        assert!(spot < -0.0004);
        let stroke = response([d, d, 0., 0.], [d; 4], 0.35);
        assert!(stroke > 0.);
        assert_eq!(stroke, response([0., 0., d, d], [d; 4], 0.35));
        assert!(response([d, d, 0., 0.], [d; 4], 0.) <= 0.);
        assert_eq!(response([0.; 4], [0.; 4], 0.35), 0.);
    }
}
