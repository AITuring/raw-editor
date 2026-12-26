//! Bounded scratch for the sensor pipeline. Each pass carries the rows
//! neighbouring the next strip before overwriting its input in place.
use super::{
    adaptive, apply_gentle_detail_enhance, filter_sensor_chroma, filter_sensor_luma, multiscale,
    rgb_to_yc_only, spatial,
};
use image::Rgb32FImage;
use rayon::prelude::*;

pub(super) struct Guide {
    rows: usize,
    data: Vec<f32>,
}

impl Guide {
    pub(super) fn new(image: &Rgb32FImage, rows: usize) -> Self {
        let (w, h) = (image.width() as usize, image.height() as usize);
        // Non-local search reaches eight rows plus two rows of patch.
        Self {
            rows,
            data: vec![0.; w * 3 * h.min(rows + 20)],
        }
    }

    pub(super) fn visit(
        &mut self,
        image: &mut Rgb32FImage,
        radius: usize,
        mut fill: impl FnMut(&mut [f32], &[f32], usize) + Send,
        mut apply: impl FnMut(&mut [f32], usize, &mut [f32]) + Send,
    ) {
        assert!(radius <= 10 && self.rows >= radius);
        let (w, h) = (image.width() as usize, image.height() as usize);
        let row = w * 3;
        // Enter the pool once per pass. Otherwise every fill and filter
        // parks the export worker and submits another external Rayon job.
        // The caller times the entire synchronous scope, including waits.
        rayon::scope(|_| {
            let mut filled = 0;
            for y in (0..h).step_by(self.rows) {
                let last = (y + self.rows).min(h);
                let start = y.saturating_sub(radius);
                let end = (last + radius).min(h);
                let guide = &mut self.data[..(end - start) * row];
                fill(
                    &mut guide[(filled - start) * row..],
                    &image.as_raw()[filled * row..end * row],
                    filled * w,
                );
                apply(&mut image.as_mut()[y * row..last * row], y - start, guide);
                filled = end;
                if last < h {
                    guide.copy_within((last - radius - start) * row.., 0);
                }
            }
        });
    }
}

pub(super) fn enhance(
    buffer: &mut Rgb32FImage,
    nr: f32,
    sharp: f32,
    iso: u32,
    version: u32,
    rows: usize,
    noise_prior: Option<super::SensorNoisePrior>,
) {
    let (w, h) = (buffer.width() as usize, buffer.height() as usize);
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let mut metal = super::metal::Filter::new(version);
    let mut guide = Guide::new(buffer, rows);
    // Only Y survives both chroma passes and the coarse chroma grid.
    let mut luma = vec![0.; w * h];
    if nr > 0. {
        let _stage = crate::export_timing::Stage::Chroma.enter();
        let noise = ((iso as f32 / 400.).log2() / 4.).clamp(0., 1.);
        let strength = (nr * 2.).min(1.);
        let sigma = (0.009 + 0.027 * noise) * (0.5 + nr);
        for stride in [1, 3] {
            let (gain, range) = if stride == 1 {
                (strength, sigma)
            } else {
                (strength * noise.sqrt(), sigma * 0.8)
            };
            guide.visit(
                buffer,
                3 * stride,
                |dst, rgb, offset| {
                    dst.par_chunks_exact_mut(3 * w)
                        .zip(rgb.par_chunks_exact(3 * w))
                        .zip(luma[offset..].par_chunks_exact_mut(w))
                        .for_each(|((line, pixels), ys)| {
                            for ((d, p), saved) in
                                line.chunks_exact_mut(3).zip(pixels.chunks_exact(3)).zip(ys)
                            {
                                let (y, cb, cr) = rgb_to_yc_only(p[0], p[1], p[2]);
                                if stride == 1 {
                                    *saved = y;
                                }
                                d.copy_from_slice(&[*saved, cb, cr]);
                            }
                        });
                },
                |rgb, first, src| {
                    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                    if metal.chroma(src, rgb, w, first, stride, gain, range, 0.) {
                        return;
                    }
                    filter_sensor_chroma::<true>(
                        rgb,
                        w,
                        first,
                        src,
                        gain,
                        range,
                        stride as isize,
                        stride == 1 && version >= 14,
                    )
                },
            );
        }
        if version >= 7 {
            let coarse_sigma = if version >= 13 && iso > 1600 {
                sigma * (1. + 0.09 * (noise * 4. - 2.).min(1.))
            } else {
                sigma
            };
            multiscale::reduce_color_noise(
                buffer,
                strength,
                noise,
                coarse_sigma,
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                &mut metal,
            );
        }
    } else {
        luma.par_chunks_mut(w)
            .zip(buffer.as_raw().par_chunks_exact(3 * w))
            .for_each(|(ys, line)| {
                for (y, p) in ys.iter_mut().zip(line.chunks_exact(3)) {
                    *y = rgb_to_yc_only(p[0], p[1], p[2]).0;
                }
            });
    }
    let luma_time = crate::export_timing::Stage::Luma.enter();
    let mut low_pass = Vec::new();
    // Horizontal moments only change the two scratch slots. Recomputing
    // those for the overlap cannot change the original luminance.
    guide.visit(
        buffer,
        10,
        |dst, _, offset| {
            for (d, y) in dst.chunks_exact_mut(3).zip(&luma[offset..]) {
                d[0] = *y;
            }
        },
        |rgb, first, src| {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if (version >= 18 || iso <= 1600) && metal.luma(src, rgb, w, first, iso, sharp) {
                return;
            }
            if version >= 6 {
                filter_sensor_luma(rgb, w, first, src, sharp, iso, version, &mut low_pass);
            } else if sharp > 0. {
                apply_gentle_detail_enhance(rgb, w, first, src, sharp, true);
            }
        },
    );
    drop(low_pass);
    drop(luma_time);
    if version >= 19 && iso > 1600 {
        let detail = crate::export_timing::Stage::Detail.enter();
        spatial::refine(buffer, &mut guide, &luma, iso, sharp, version, noise_prior);
        drop(detail);
        drop(luma);
        if version >= 23 {
            let _stage = crate::export_timing::Stage::Chroma.enter();
            adaptive::chroma(buffer, &mut guide, iso, nr);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_sensor_stages_match_unbroken_rows() {
        for (w, h) in [(5, 9), (25, 129), (77, 259), (173, 305)] {
            let original = Rgb32FImage::from_fn(w, h, |x, y| {
                image::Rgb(std::array::from_fn(|c| {
                    0.009 + 0.00004 * ((x * 13 + y * 7 + c as u32 * 79 + x * y) % 947) as f32
                }))
            });
            let high_prior = Some(super::super::SensorNoisePrior {
                read: 0.000004,
                shot: 0.00210,
            });
            for (iso, version, nr, prior) in [
                (800, 5, 0.5, None),
                (1600, 13, 0.3, None),
                (2500, 19, 0., None),
                (5000, 26, 0.5, None),
                (6400, 27, 0.75, None),
                (6400, 27, 0.75, high_prior),
            ] {
                let mut whole = original.clone();
                let mut striped = original.clone();
                enhance(&mut whole, nr, 0.35, iso, version, 512, prior);
                enhance(&mut striped, nr, 0.35, iso, version, 32, prior);
                for (i, (a, b)) in whole.iter().zip(striped.iter()).enumerate() {
                    assert_eq!(
                        a.to_bits(),
                        b.to_bits(),
                        "{w}x{h} ISO {iso} v{version} at {i}"
                    );
                }
            }
        }
    }
}
