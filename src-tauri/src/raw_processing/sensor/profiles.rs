//! Built-in calibrations shared by the sensor RGB and Bayer noise stages.
//! These corrections are tied to existing process versions. When recalibrating
//! a body, keep its old data for old edits, as with the Z 6's V7 hue map.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};

const DATA: &str = include_str!("profiles-v1.json");

// Rows add multiples of R-G and B-G to linear RGB (scripts/four-camera-fit.py).
pub(super) type Residual = [[f32; 2]; 3];
// Quadratic corrections to red and blue at fixed luminance, fitted by
// scripts/four-camera-map.py and, for the V8 Z 6 revision, four-camera-z6.py.
pub(super) type HueMap = [[f32; 5]; 2];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Library {
    schema: u32,
    profiles: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    makes: Vec<String>,
    models: Vec<String>,
    calibration: Calibration,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Calibration {
    exposure_ev: f32,
    #[serde(default)]
    residual: Residual,
    hue_map: Option<HueMap>,
    hue_map_v7: Option<HueMap>,
    dual_illuminant: Option<ChartPair>,
    warm: Option<Warm>,
    // Normalized green variance / signal, estimated from V11 Haar samples.
    noise_slope6400: Option<f32>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Warm {
    pub shadow_chroma: f32,
    pub exposure_ev: f32,
    pub high_iso_red: f32,
}

// scripts/fit-dual-illuminant.py uses separately exposure-matched captures.
#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChartPair {
    d65: Chart,
    a: Chart,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Chart {
    wb_blue_red: [u16; 2],
    residual: Residual,
}

impl Chart {
    fn ratio(&self) -> f32 {
        let [blue, red] = self.wb_blue_red;
        f32::from(blue) / f32::from(red)
    }
}

fn bounded<const ROWS: usize, const COLS: usize>(matrix: &[[f32; COLS]; ROWS]) -> bool {
    matrix.iter().flatten().all(|v| v.abs() <= 1.)
}

impl Calibration {
    fn validate(&self) -> Result<()> {
        ensure!(self.exposure_ev.abs() <= 5., "invalid exposure offset");
        ensure!(bounded(&self.residual), "invalid RGB residual");
        ensure!(
            self.hue_map_v7.is_none() || self.hue_map.is_some(),
            "missing current hue map"
        );
        for map in self.hue_map.iter().chain(&self.hue_map_v7) {
            ensure!(bounded(map), "invalid hue map");
        }
        if let Some(pair) = self.dual_illuminant {
            for anchor in [pair.d65, pair.a] {
                ensure!(
                    !anchor.wb_blue_red.contains(&0),
                    "invalid chart white balance"
                );
                ensure!(bounded(&anchor.residual), "invalid chart residual");
            }
            ensure!(
                pair.d65.ratio() < pair.a.ratio(),
                "invalid chart anchor order"
            );
        }
        if let Some(w) = self.warm {
            ensure!(
                (0.0..=1.).contains(&w.shadow_chroma)
                    && (-1.0..=0.).contains(&w.exposure_ev)
                    && (0.0..=1.).contains(&w.high_iso_red),
                "invalid warm-light correction"
            );
        }
        if let Some(slope) = self.noise_slope6400 {
            ensure!(slope > 0. && slope <= 1., "invalid noise slope");
        }
        Ok(())
    }
}

// Never infer a model from a filename or match another body by prefix.
fn camera_key(make: &str, model: &str) -> (String, String) {
    let make = make.trim().to_ascii_uppercase();
    let key = model
        .to_ascii_uppercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '_' | '-'))
        .collect();
    (make, key)
}

type Index = HashMap<(String, String), Calibration>;

fn load(data: &str) -> Result<Index> {
    let library: Library = serde_json::from_str(data)?;
    ensure!(
        library.schema == 1,
        "unsupported camera library schema {}",
        library.schema
    );
    ensure!(!library.profiles.is_empty(), "empty camera library");
    let mut index = Index::new();
    for entry in library.profiles {
        ensure!(
            !entry.makes.is_empty() && !entry.models.is_empty(),
            "missing aliases"
        );
        entry
            .calibration
            .validate()
            .with_context(|| entry.models[0].clone())?;
        for make in &entry.makes {
            for model in &entry.models {
                let key = camera_key(make, model);
                ensure!(
                    !key.0.is_empty() && !key.1.trim().is_empty(),
                    "empty camera alias"
                );
                ensure!(
                    index.insert(key, entry.calibration).is_none(),
                    "duplicate camera alias {make} {model}"
                );
            }
        }
    }
    Ok(index)
}

static PROFILES: LazyLock<Index> = LazyLock::new(|| {
    load(DATA).unwrap_or_else(|error| {
        log::error!("Invalid embedded camera library, using generic calibration: {error:#}");
        Index::new()
    })
});

fn lookup(make: &str, model: &str) -> Option<&'static Calibration> {
    PROFILES.get(&camera_key(make, model))
}

pub(super) fn camera_profile(
    make: &str,
    model: &str,
    version: u32,
) -> (f32, Residual, Option<HueMap>) {
    let Some(profile) = lookup(make, model) else {
        return (0., [[0.; 2]; 3], None);
    };
    let hue = if version < 8 {
        profile.hue_map_v7.or(profile.hue_map)
    } else {
        profile.hue_map
    };
    (profile.exposure_ev, profile.residual, hue)
}

pub(super) fn warm(make: &str, model: &str) -> Option<Warm> {
    lookup(make, model)?.warm
}

pub(crate) fn noise_slope(make: &str, model: &str) -> f32 {
    lookup(make, model)
        .and_then(|p| p.noise_slope6400)
        .unwrap_or(0.00085)
}

// Use the capture WB before user adjustments. Interpolate in log gain so
// scaling all coefficients by the same factor has no effect.
pub(super) fn chart_residual(make: &str, model: &str, wb: [f32; 3]) -> Option<Residual> {
    let pair = lookup(make, model)?.dual_illuminant?;
    if !wb.iter().all(|v| v.is_finite() && *v > 0.) {
        return None;
    }
    let day = pair.d65.ratio();
    let warm = pair.a.ratio();
    let t = (((wb[2] / wb[0]) / day).ln() / (warm / day).ln()).clamp(0., 1.);
    Some(std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let d = pair.d65.residual[i][j];
            d + t * (pair.a.residual[i][j] - d)
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn builtins_use_the_same_exact_aliases_for_color_and_noise() {
        load(DATA).expect("invalid embedded camera library");
        for (make, model, alias, ev, slope) in [
            ("NIKON CORPORATION", "Nikon Z 6", "z-6", 0.08, 0.00087),
            ("nikon", "NIKON Z 7_2", "z7ii", -0.07, 0.00198),
            (" Sony ", "ILCE-7M4", "a7 iv", 0.03, 0.00106),
            ("SONY", "ILCE-7RM5", "a7rv", 0., 0.00210),
        ] {
            let profile = camera_profile(make, model, 15);
            assert_eq!(profile.0, ev);
            assert!(profile.2.is_some());
            assert_eq!(profile, camera_profile(make, alias, 14));
            assert_eq!(noise_slope(make, model), slope);
            assert_eq!(noise_slope(make, alias), slope);
        }
        for (make, model) in [
            ("Nikon", "Z 6II"),
            ("Nikon", "Z 6III"),
            ("Sony", "ILCE-7RM5A"),
            ("Other", "Z6"),
            ("", "A7IV"),
        ] {
            assert_eq!(camera_profile(make, model, 15), (0., [[0.; 2]; 3], None));
            assert_eq!(noise_slope(make, model), 0.00085);
            assert!(warm(make, model).is_none());
            assert!(chart_residual(make, model, [1.; 3]).is_none());
        }
        assert_eq!(noise_slope("Sony", "ILCE-7M2"), 0.00085);
    }

    #[test]
    fn library_rejects_ambiguous_aliases_and_invalid_or_misspelled_values() {
        let library: Value = serde_json::from_str(DATA).unwrap();
        for (path, value) in [
            ("/schema", json!(2)),
            ("/profiles/0/models", json!(["Z 6", "z-6"])),
            ("/profiles/1/models", json!(["NIKON Z 6"])),
            ("/profiles/0/makes", json!([])),
            ("/profiles/0/calibration/noiseSlope6400", json!(-0.1)),
            ("/profiles/0/calibration/hueMap/0", json!([0.1])),
            ("/profiles/0/calibration/residual/0/1", json!(1e15)),
            ("/profiles/0/calibration/warm/exposureEv", json!(1.0)),
            (
                "/profiles/4/calibration/dualIlluminant/d65/wbBlueRed",
                json!([1, 0]),
            ),
            (
                "/profiles/4/calibration/dualIlluminant/a/wbBlueRed",
                json!([1, 5]),
            ),
        ] {
            let mut damaged = library.clone();
            *damaged.pointer_mut(path).unwrap() = value;
            assert!(load(&damaged.to_string()).is_err(), "{path}");
        }
        let mut damaged = library;
        damaged["profiles"][0]["calibration"]["noiseSlop6400"] = json!(0.001);
        assert!(load(&damaged.to_string()).is_err());
    }
}
