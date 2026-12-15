use crate::app_settings::{AppSettings, get_cached_settings};
use crate::app_state::{AppState, LoadedImage};
use crate::dcp_profile::DcpStyle;
use crate::exif_processing;
use crate::file_management::{parse_virtual_path, read_file_mapped};
use crate::formats::is_raw_file;
use crate::image_processing::ImageMetadata;
#[cfg(test)]
use crate::psd_loader::load_psd_image;
use anyhow::Result;
use image::{DynamicImage, GenericImageView};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, atomic::Ordering};
#[derive(serde::Serialize)]
pub struct LoadImageResult {
    pub width: u32,
    pub height: u32,
    pub metadata: ImageMetadata,
    pub exif: HashMap<String, String>,
    pub is_raw: bool,
    pub dcp_profile_path: Option<String>,
    pub dcp_warning: Option<String>,
    pub sensor_processing: u32,
    pub dcp_style: DcpStyle,
    pub raw_defaults: Option<RawDefaults>,
}

#[cfg(test)]
mod dcp_tests;
mod source_decode;

use source_decode::extract_fast_embedded_preview;
use source_decode::extract_fast_embedded_preview_jpeg;
pub(crate) use source_decode::load_base_image_from_bytes_with_exif_persistence;
pub(crate) use source_decode::raw_profile_choice;
#[cfg(test)]
use source_decode::read_embedded_icc;
#[cfg(test)]
use source_decode::settings_with_raw_profile;
pub use source_decode::{
    load_base_image_from_bytes, load_base_image_from_bytes_without_exif_persistence,
    load_image_with_orientation,
};

mod patch_compositing;

pub use patch_compositing::{
    composite_patches_on_image, composite_patches_on_image_cow, load_and_composite,
};

fn decoded_cache_key(source: &str, raw_profile: Option<&str>) -> String {
    match raw_profile {
        Some(profile) => format!("{source}\0{profile}"),
        None => source.to_owned(),
    }
}

/// The UI compares this snapshot with acknowledged settings. Explicit
/// per-photo profiles (including the built-in choice) mask the global DCP.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawDefaults {
    dcp_profile_path: Option<String>,
    raw_highlight_compression: f32,
    raw_preprocessing_color_nr: f32,
    raw_preprocessing_sharpening: f32,
    linear_raw_mode: String,
}

/// All options that change the decoded buffer. The loader, prefetch,
/// batch export and cache lookup must agree before sharing an image.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RawDecode {
    profile: Option<String>,
    version: u32,
    style: DcpStyle,
    white_balance: crate::dcp_profile::WhiteBalanceShift,
    defaults: Option<RawDefaults>,
    profile_revision: Option<(u64, Option<std::time::SystemTime>)>,
}

impl RawDecode {
    pub(crate) fn from_edits(is_raw: bool, edits: &Value) -> Self {
        if !is_raw {
            return Self::default();
        }
        let version = crate::image_processing::sensor_version(edits);
        let profile = raw_profile_choice(edits).map(str::to_owned);
        let white_balance = if version >= 15 && profile.as_deref() != Some("") {
            crate::image_processing::white_balance_shift_from_edits(edits)
        } else {
            crate::dcp_profile::WhiteBalanceShift::default()
        };
        Self {
            profile,
            version,
            style: if version >= 15 {
                DcpStyle::from_edit(&edits["dcpStyle"])
            } else {
                DcpStyle::Calibration
            },
            white_balance,
            ..Self::default()
        }
    }

    pub(crate) fn for_cache(is_raw: bool, edits: &Value, settings: &AppSettings) -> Self {
        let mut decode = Self::from_edits(is_raw, edits);
        if !is_raw {
            return decode;
        }
        let global = if decode.profile.is_none() {
            settings.dcp_profile_path.clone()
        } else {
            None
        };
        let effective_dcp = decode
            .profile
            .as_deref()
            .or(global.as_deref())
            .map(str::trim)
            .filter(|path| !path.is_empty());
        if effective_dcp.is_none() {
            decode.white_balance = crate::dcp_profile::WhiteBalanceShift::default();
        }
        decode.profile_revision = effective_dcp
            .and_then(|path| fs::metadata(path).ok())
            .map(|info| (info.len(), info.modified().ok()));
        decode.defaults = Some(RawDefaults {
            dcp_profile_path: global,
            raw_highlight_compression: settings.raw_highlight_compression.unwrap_or(2.5),
            raw_preprocessing_color_nr: settings.raw_preprocessing_color_nr.unwrap_or(0.5),
            raw_preprocessing_sharpening: settings.raw_preprocessing_sharpening.unwrap_or(0.35),
            linear_raw_mode: settings.linear_raw_mode.clone(),
        });
        decode
    }

    /// Subtracts white-balance shifts already baked into the DCP sensor decode
    /// so the post-decode GPU shader does not double-apply white balance.
    pub(crate) fn adjust_shader_white_balance(
        &self,
        global: &mut crate::image_processing::GlobalAdjustments,
    ) {
        if self.white_balance.is_neutral() {
            return;
        }
        global.temperature -= self.white_balance.temperature_shader;
        global.tint -= self.white_balance.tint_shader;
    }

    fn preview_decode(&self, settings: &AppSettings) -> (Self, Option<String>) {
        if self.defaults.is_some() {
            let selected =
                source_decode::settings_with_raw_profile(settings, self.profile.as_deref());
            if let Err(err) = source_decode::selected_dcp(&selected) {
                // Never cache fallback pixels under the requested profile or reuse them in exports.
                let mut fallback = self.clone();
                fallback.profile = Some(String::new());
                fallback.profile_revision = None;
                fallback.white_balance = crate::dcp_profile::WhiteBalanceShift::default();
                return (fallback, Some(err.to_string()));
            }
        }
        (self.clone(), None)
    }

    /// Returns true when two decodes share the same sensor profile, process
    /// version, style and decode defaults, differing at most in white balance.
    pub(crate) fn matches_base(&self, other: &Self) -> bool {
        self.profile == other.profile
            && self.version == other.version
            && self.style == other.style
            && self.defaults == other.defaults
            && self.profile_revision == other.profile_revision
    }

    pub(crate) fn cache_key(&self, source: &str) -> String {
        let mut key = decoded_cache_key(source, self.profile.as_deref());
        if self.version != 0 {
            key.push_str(&format!("\0\0v{}", self.version));
        }
        if let Some(defaults) = &self.defaults {
            key.push_str(&format!("\0{defaults:?}\0{:?}", self.profile_revision));
        }
        match self.style {
            DcpStyle::Calibration => (),
            DcpStyle::Look => key.push_str("\0look"),
            DcpStyle::Full => key.push_str("\0full"),
        }
        if !self.white_balance.is_neutral() {
            key.push_str(&format!(
                "\0wb:{:x}:{:x}",
                self.white_balance.temperature_shader.to_bits(),
                self.white_balance.tint_shader.to_bits(),
            ));
        }
        key
    }
}

fn saved_decode(source: &str, sidecar_path: &Path, settings: &AppSettings) -> (String, RawDecode) {
    let decode = if is_raw_file(source) {
        RawDecode::for_cache(
            true,
            &exif_processing::load_sidecar(sidecar_path).adjustments,
            settings,
        )
    } else {
        RawDecode::default()
    };
    (decode.cache_key(source), decode)
}

#[tauri::command]
pub fn is_image_cached(
    path: String,
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> bool {
    let (source_path, sidecar_path) = parse_virtual_path(&path);
    let source_path_str = source_path.to_string_lossy().to_string();
    let (cache_key, _) = saved_decode(
        &source_path_str,
        &sidecar_path,
        &get_cached_settings(&app_handle),
    );
    state
        .decoded_image_cache
        .lock()
        .unwrap()
        .get(&cache_key)
        .is_some()
}

#[tauri::command]
pub async fn load_image(
    path: String,
    raw_profile_override: Option<Value>,
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
) -> Result<LoadImageResult, String> {
    let my_generation = state.load_image_generation.fetch_add(1, Ordering::SeqCst) + 1;
    state.prefetch_generation.fetch_add(1, Ordering::SeqCst);
    let generation_tracker = state.load_image_generation.clone();
    let cancel_token = Some((generation_tracker.clone(), my_generation));

    {
        *state.original_image.lock().unwrap() = None;
        *state.cached_preview.lock().unwrap() = None;
        *state.gpu_image_cache.lock().unwrap() = None;
        *state.ai_warped_preview_cache.lock().unwrap() = None;
        *state.full_transformed_cache.lock().unwrap() = None;

        state.mask_cache.lock().unwrap().clear();
        state.patch_cache.lock().unwrap().clear();
        state.geometry_cache.lock().unwrap().clear();

        *state.denoise_result.lock().unwrap() = None;
        *state.hdr_result.lock().unwrap() = None;
        *state.panorama_result.lock().unwrap() = None;
        if let Some(ai_state) = state.ai_state.lock().unwrap().as_mut() {
            ai_state.embeddings = None;
            ai_state.depth_map = None;
        }
    }

    let (source_path, sidecar_path) = parse_virtual_path(&path);
    let source_path_str = source_path.to_string_lossy().to_string();

    let app_settings = get_cached_settings(&app_handle);
    let mut metadata = exif_processing::load_sidecar(&sidecar_path);
    if app_settings.enable_xmp_sync.unwrap_or(false)
        && crate::file_management::sync_metadata_from_xmp(&source_path, &mut metadata)
    {
        let _ = exif_processing::save_sidecar(&sidecar_path, &metadata);
    }

    let is_raw = is_raw_file(&source_path_str);
    let decode_edits = raw_profile_override
        .as_ref()
        .unwrap_or(&metadata.adjustments);
    let requested = RawDecode::for_cache(is_raw, decode_edits, &app_settings);
    let (decode, dcp_warning) = requested.preview_decode(&app_settings);
    let cache_key = decode.cache_key(&source_path_str);

    let path_clone = source_path_str.clone();

    let cached_data = state.decoded_image_cache.lock().unwrap().get(&cache_key);

    let (pristine_arc, exif_data) = if let Some((cached_img, cached_exif)) = cached_data {
        (cached_img, cached_exif)
    } else {
        if crate::file_management::is_cloud_placeholder(&source_path) {
            return Err(format!(
                "'{}' is stored in iCloud and hasn't been downloaded yet. Download it in Finder, then try again.",
                source_path_str
            ));
        }

        let decode = decode.clone();
        let (pristine_img, exif_data_loaded) = tokio::task::spawn_blocking(move || {
            if generation_tracker.load(Ordering::SeqCst) != my_generation {
                return Err("Load cancelled".to_string());
            }

            let result: Result<(DynamicImage, HashMap<String, String>), String> =
                (|| match read_file_mapped(Path::new(&path_clone)) {
                    Ok(mmap) => {
                        if generation_tracker.load(Ordering::SeqCst) != my_generation {
                            return Err("Load cancelled".to_string());
                        }

                        let img = load_base_image_from_bytes_with_exif_persistence(
                            &mmap,
                            &path_clone,
                            false,
                            &app_settings,
                            cancel_token.clone(),
                            true,
                            &decode,
                        )
                        .map_err(|e| e.to_string())?;
                        let exif = exif_processing::read_exif_data(&path_clone, &mmap);
                        Ok((img, exif))
                    }
                    Err(e) => {
                        log::warn!(
                            "Failed to memory-map file '{}': {}. Falling back to standard read.",
                            path_clone,
                            e
                        );
                        let bytes = fs::read(&path_clone).map_err(|io_err| {
                            format!("Fallback read failed for {}: {}", path_clone, io_err)
                        })?;

                        if generation_tracker.load(Ordering::SeqCst) != my_generation {
                            return Err("Load cancelled".to_string());
                        }

                        let img = load_base_image_from_bytes_with_exif_persistence(
                            &bytes,
                            &path_clone,
                            false,
                            &app_settings,
                            cancel_token.clone(),
                            true,
                            &decode,
                        )
                        .map_err(|e| e.to_string())?;
                        let exif = exif_processing::read_exif_data(&path_clone, &bytes);
                        Ok((img, exif))
                    }
                })();
            result
        })
        .await
        .map_err(|e| e.to_string())??;

        let arc_img = Arc::new(pristine_img);

        if state.load_image_generation.load(Ordering::SeqCst) != my_generation {
            return Err("Load cancelled".to_string());
        }
        state.decoded_image_cache.lock().unwrap().insert(
            cache_key,
            arc_img.clone(),
            exif_data_loaded.clone(),
        );

        (arc_img, exif_data_loaded)
    };

    if state.load_image_generation.load(Ordering::SeqCst) != my_generation {
        return Err("Load cancelled".to_string());
    }

    let (orig_width, orig_height) = pristine_arc.dimensions();
    let mut original_image = state.original_image.lock().unwrap();
    if state.load_image_generation.load(Ordering::SeqCst) != my_generation {
        return Err("Load cancelled".to_string());
    }
    *original_image = Some(LoadedImage {
        path,
        image: pristine_arc,
        is_raw,
        decode: decode.clone(),
    });

    Ok(LoadImageResult {
        width: orig_width,
        height: orig_height,
        metadata,
        exif: exif_data,
        is_raw,
        dcp_profile_path: requested.profile,
        dcp_warning,
        sensor_processing: decode.version,
        dcp_style: decode.style,
        raw_defaults: decode.defaults,
    })
}

const FAST_EMBEDDED_PREVIEW_MAX_EDGE: u32 = 1920;

#[tauri::command]
pub async fn load_fast_embedded_preview(
    path: String,
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<tauri::ipc::Response, String> {
    let (source_path, sidecar_path) = parse_virtual_path(&path);
    let source_path_str = source_path.to_string_lossy().to_string();

    if !is_raw_file(&source_path_str) || crate::file_management::is_cloud_placeholder(&source_path)
    {
        return Ok(tauri::ipc::Response::new(Vec::new()));
    }

    let (cache_key, _) = saved_decode(
        &source_path_str,
        &sidecar_path,
        &get_cached_settings(&app_handle),
    );
    let already_cached = state
        .decoded_image_cache
        .lock()
        .unwrap()
        .get(&cache_key)
        .is_some();
    if already_cached {
        return Ok(tauri::ipc::Response::new(Vec::new()));
    }

    let bytes_result = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let mapped = read_file_mapped(Path::new(&source_path_str)).ok();
        let owned;
        let raw_bytes: &[u8] = if let Some(ref mmap) = mapped {
            mmap
        } else {
            owned = match fs::read(&source_path_str) {
                Ok(bytes) => bytes,
                Err(_) => return Ok(Vec::new()),
            };
            &owned
        };

        if let Some(jpeg) = extract_fast_embedded_preview_jpeg(raw_bytes, &source_path_str) {
            return Ok(jpeg);
        }

        let Some(img) = extract_fast_embedded_preview(raw_bytes, &source_path_str) else {
            return Ok(Vec::new());
        };

        let (w, h) = img.dimensions();
        let resized = if w.max(h) > FAST_EMBEDDED_PREVIEW_MAX_EDGE {
            img.resize(
                FAST_EMBEDDED_PREVIEW_MAX_EDGE,
                FAST_EMBEDDED_PREVIEW_MAX_EDGE,
                image::imageops::FilterType::Triangle,
            )
        } else {
            img
        };

        let rgb = resized.to_rgb8();
        crate::color_management::srgb_preview_encoder(mozjpeg_rs::Preset::BaselineFastest)
            .quality(82)
            .encode_rgb(rgb.as_raw(), rgb.width(), rgb.height())
            .map_err(|error| format!("Failed to encode fast embedded preview: {error}"))
    })
    .await
    .map_err(|error| format!("Fast embedded preview task failed: {error}"))??;

    Ok(tauri::ipc::Response::new(bytes_result))
}

// Explicit recovery only. Never insert a preview into the developed image cache.
fn write_embedded_preview(source: &Path, destination: &Path) -> anyhow::Result<()> {
    use std::io::Write;

    anyhow::ensure!(is_raw_file(source), "Expected a RAW source");
    anyhow::ensure!(
        destination
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg")),
        "Choose a JPEG destination"
    );
    let source_name = source.to_string_lossy();
    let preview = match read_file_mapped(source) {
        Ok(bytes) => extract_fast_embedded_preview(&bytes, &source_name),
        Err(_) => extract_fast_embedded_preview(&fs::read(source)?, &source_name),
    }
    .ok_or_else(|| anyhow::anyhow!("No embedded preview available"))?
    .into_rgb8();
    let jpeg = crate::color_management::srgb_preview_encoder(mozjpeg_rs::Preset::BaselineFastest)
        .quality(95)
        .encode_rgb(preview.as_raw(), preview.width(), preview.height())
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let mut tmp = tempfile::NamedTempFile::new_in(destination.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(&jpeg)?;
    tmp.persist_noclobber(destination)?;
    Ok(())
}

#[tauri::command]
pub async fn save_embedded_preview(path: String, output_path: String) -> Result<(), String> {
    let (source, _) = parse_virtual_path(&path);
    tokio::task::spawn_blocking(move || write_embedded_preview(&source, Path::new(&output_path)))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

const MAX_NEIGHBOR_PREFETCH_COUNT: usize = 3;

#[tauri::command]
pub fn prefetch_neighbor_images(
    paths: Vec<String>,
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
) {
    let my_prefetch_gen = state.prefetch_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let load_gen_snapshot = state.load_image_generation.load(Ordering::SeqCst);
    let prefetch_tracker = state.prefetch_generation.clone();
    let load_tracker = state.load_image_generation.clone();
    let settings = get_cached_settings(&app_handle);

    let mut unique_sources = Vec::with_capacity(MAX_NEIGHBOR_PREFETCH_COUNT);
    for raw_path in paths {
        let (source_path, sidecar_path) = parse_virtual_path(&raw_path);
        let source_str = source_path.to_string_lossy().to_string();
        if source_str.is_empty()
            || unique_sources
                .iter()
                .any(|(path, sidecar)| path == &source_str && sidecar == &sidecar_path)
        {
            continue;
        }
        if crate::file_management::is_cloud_placeholder(&source_path) {
            continue;
        }
        unique_sources.push((source_str, sidecar_path));
        if unique_sources.len() >= MAX_NEIGHBOR_PREFETCH_COUNT {
            break;
        }
    }

    if unique_sources.is_empty() {
        return;
    }

    // A synchronous IPC command can run on the WebView thread, outside Tokio.
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;

        for (source_path_str, sidecar_path) in unique_sources {
            if prefetch_tracker.load(Ordering::SeqCst) != my_prefetch_gen
                || load_tracker.load(Ordering::SeqCst) != load_gen_snapshot
            {
                return;
            }

            let app_state = app_handle.state::<AppState>();
            let (cache_key, decode) = saved_decode(&source_path_str, &sidecar_path, &settings);

            let already_cached = app_state
                .decoded_image_cache
                .lock()
                .unwrap()
                .get(&cache_key)
                .is_some();
            if already_cached {
                continue;
            }

            let cancel_token = Some((prefetch_tracker.clone(), my_prefetch_gen));
            let decoded = match read_file_mapped(Path::new(&source_path_str)) {
                Ok(mmap) => load_base_image_from_bytes_with_exif_persistence(
                    &mmap,
                    &source_path_str,
                    false,
                    &settings,
                    cancel_token,
                    false,
                    &decode,
                )
                .ok()
                .map(|img| {
                    let exif = exif_processing::read_exif_data(&source_path_str, &mmap);
                    (img, exif)
                }),
                Err(_) => fs::read(&source_path_str).ok().and_then(|bytes| {
                    load_base_image_from_bytes_with_exif_persistence(
                        &bytes,
                        &source_path_str,
                        false,
                        &settings,
                        cancel_token,
                        false,
                        &decode,
                    )
                    .ok()
                    .map(|img| {
                        let exif = exif_processing::read_exif_data(&source_path_str, &bytes);
                        (img, exif)
                    })
                }),
            };

            if prefetch_tracker.load(Ordering::SeqCst) != my_prefetch_gen
                || load_tracker.load(Ordering::SeqCst) != load_gen_snapshot
            {
                return;
            }

            if let Some((img, exif)) = decoded {
                app_state.decoded_image_cache.lock().unwrap().insert(
                    cache_key,
                    Arc::new(img),
                    exif,
                );
            }
        }
    });
}

#[cfg(test)]
mod color_profile_tests;

#[cfg(test)]
mod raw_profile_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn raw_cache_uses_only_effective_defaults_and_detects_restored_profiles() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("global.dcp");
        let mut settings = AppSettings::default();
        let decode =
            |edits: Value, settings: &AppSettings| RawDecode::for_cache(true, &edits, settings);
        let inherited = decode(Value::Null, &settings);
        let builtin = decode(json!({"dcpProfilePath": ""}), &settings);
        let custom = decode(json!({"dcpProfilePath": "other.dcp"}), &settings);
        settings.dcp_profile_path = Some(profile.to_string_lossy().into_owned());
        let missing = decode(Value::Null, &settings);
        assert_ne!(missing.cache_key("x"), inherited.cache_key("x"));
        fs::write(profile, b"changed").unwrap();
        let restored = decode(Value::Null, &settings);
        assert_ne!(missing, restored);
        assert_ne!(missing.cache_key("x"), restored.cache_key("x"));
        assert_eq!(builtin, decode(json!({"dcpProfilePath": ""}), &settings));
        assert_eq!(
            custom,
            decode(json!({"dcpProfilePath": "other.dcp"}), &settings)
        );
        settings.raw_preprocessing_color_nr = Some(0.8);
        assert_ne!(restored, decode(Value::Null, &settings));
        assert_ne!(builtin, decode(json!({"dcpProfilePath": ""}), &settings));
        assert_eq!(
            RawDecode::default(),
            RawDecode::for_cache(false, &Value::Null, &settings)
        );
    }

    #[test]
    fn raw_cache_separates_sensor_and_legacy_decodes() {
        let fresh = RawDecode::from_edits(true, &Value::Null);
        assert_eq!(
            fresh,
            RawDecode::from_edits(true, &json!({"processVersion":26}))
        );
        assert_ne!(
            fresh,
            RawDecode::from_edits(true, &json!({"processVersion":21}))
        );
        assert_eq!(
            RawDecode::from_edits(true, &json!({"processVersion":21})),
            RawDecode::from_edits(true, &json!({"processVersion":19}))
        );
        let mut keys = std::collections::HashSet::new();
        for profile in [None, Some(""), Some("camera.dcp")] {
            for version in std::iter::once(2).chain(5..=20).chain(22..=27) {
                let edits = json!({"processVersion": version, "dcpProfilePath": profile});
                let decode = RawDecode::from_edits(true, &edits);
                assert!(keys.insert(decode.cache_key("sample.NEF")));
                assert_eq!(decode.style, DcpStyle::Calibration);
                for mode in ["look", "full"] {
                    let mut styled = edits.clone();
                    styled["dcpStyle"] = json!(mode);
                    let other = RawDecode::from_edits(true, &styled);
                    assert_eq!(decode != other, version >= 15);
                    assert_eq!(keys.insert(other.cache_key("sample.NEF")), version >= 15);
                }
                assert_eq!(RawDecode::from_edits(false, &edits), RawDecode::default());
            }
        }
    }

    #[test]
    fn raw_decode_unifies_dcp_white_balance_without_double_applying_shader() {
        let settings = AppSettings::default();
        let edits_with_dcp = json!({
            "processVersion": 26,
            "dcpProfilePath": "camera.dcp",
            "temperature": 40,
            "tint": 15
        });
        let decode_dcp = RawDecode::for_cache(true, &edits_with_dcp, &settings);
        let decode_neutral = RawDecode::for_cache(
            true,
            &json!({"processVersion": 26, "dcpProfilePath": "camera.dcp"}),
            &settings,
        );
        assert_ne!(decode_dcp, decode_neutral);
        assert_ne!(
            decode_dcp.cache_key("a.DNG"),
            decode_neutral.cache_key("a.DNG")
        );

        let mut global =
            crate::image_processing::get_all_adjustments_from_json(&edits_with_dcp, true, None)
                .global;
        assert!(global.temperature > 0.0 && global.tint > 0.0);
        decode_dcp.adjust_shader_white_balance(&mut global);
        assert!(global.temperature.abs() < 1e-6);
        assert!(global.tint.abs() < 1e-6);

        // Built-in RAW (no DCP) must keep white balance in the GPU shader.
        let edits_builtin = json!({"processVersion": 26, "temperature": 40, "tint": 15});
        let decode_builtin = RawDecode::for_cache(true, &edits_builtin, &settings);
        assert_eq!(
            decode_builtin,
            RawDecode::for_cache(true, &json!({"processVersion": 26}), &settings)
        );
        let mut global_builtin =
            crate::image_processing::get_all_adjustments_from_json(&edits_builtin, true, None)
                .global;
        let expected_temp = global_builtin.temperature;
        let expected_tint = global_builtin.tint;
        decode_builtin.adjust_shader_white_balance(&mut global_builtin);
        assert_eq!(global_builtin.temperature, expected_temp);
        assert_eq!(global_builtin.tint, expected_tint);
    }

    #[test]
    fn raw_decode_matches_base_and_cancels_baked_wb_for_original_preview() {
        let settings = AppSettings::default();
        let warm = RawDecode::for_cache(
            true,
            &json!({
                "processVersion": 26,
                "dcpProfilePath": "camera.dcp",
                "dcpStyle": "calibration",
                "temperature": 40,
                "tint": -12
            }),
            &settings,
        );
        let cool = RawDecode::for_cache(
            true,
            &json!({
                "processVersion": 26,
                "dcpProfilePath": "camera.dcp",
                "dcpStyle": "calibration",
                "temperature": -20,
                "tint": 8
            }),
            &settings,
        );
        let different_style = RawDecode::for_cache(
            true,
            &json!({
                "processVersion": 26,
                "dcpProfilePath": "camera.dcp",
                "dcpStyle": "look",
                "temperature": 40,
                "tint": -12
            }),
            &settings,
        );
        let different_version = RawDecode::for_cache(
            true,
            &json!({
                "processVersion": 21,
                "dcpProfilePath": "camera.dcp",
                "dcpStyle": "calibration",
                "temperature": 40,
                "tint": -12
            }),
            &settings,
        );

        assert!(warm.matches_base(&cool));
        assert!(!warm.matches_base(&different_style));
        assert!(!warm.matches_base(&different_version));

        // Original preview (`\`) strips WB to neutral; subtracting the baked DCP WB
        // cancels out what was applied during sensor decode.
        let mut original_global = crate::image_processing::get_all_adjustments_from_json(
            &json!({"processVersion": 26}),
            true,
            None,
        )
        .global;
        let baked = crate::image_processing::get_all_adjustments_from_json(
            &json!({"processVersion": 26, "temperature": 40, "tint": -12}),
            true,
            None,
        )
        .global;
        warm.adjust_shader_white_balance(&mut original_global);
        assert!((original_global.temperature + baked.temperature).abs() < 1e-6);
        assert!((original_global.tint + baked.tint).abs() < 1e-6);
    }

    #[test]
    fn raw_profile_selection_distinguishes_global_default_builtin_and_custom() {
        let settings = crate::app_settings::AppSettings {
            dcp_profile_path: Some("/profiles/global.dcp".to_owned()),
            ..Default::default()
        };
        let missing = raw_profile_choice(&Value::Null);
        let builtin_value = json!({"dcpProfilePath": ""});
        let custom_value = json!({"dcpProfilePath": "/profiles/per-photo.DCP"});
        let builtin = raw_profile_choice(&builtin_value);
        let custom = raw_profile_choice(&custom_value);
        assert_eq!(
            settings_with_raw_profile(&settings, missing).dcp_profile_path,
            settings.dcp_profile_path
        );
        assert!(
            settings_with_raw_profile(&settings, builtin)
                .dcp_profile_path
                .is_none()
        );
        assert_eq!(
            settings_with_raw_profile(&settings, custom)
                .dcp_profile_path
                .as_deref(),
            custom
        );
        assert_ne!(
            decoded_cache_key("image.ARW", missing),
            decoded_cache_key("image.ARW", builtin)
        );
        assert_ne!(
            decoded_cache_key("image.ARW", builtin),
            decoded_cache_key("image.ARW", custom)
        );
        assert!(raw_profile_choice(&json!({"dcpProfilePath": "notes.txt"})).is_none());
    }
}

#[cfg(test)]
mod raw_decode_tests {
    use super::*;

    #[test]
    fn embedded_jpeg_is_only_available_as_an_explicit_preview() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("preview-only.nef");
        let output = dir.path().join("preview.jpg");
        let jpeg =
            crate::color_management::srgb_preview_encoder(mozjpeg_rs::Preset::BaselineFastest)
                .encode_rgb(&[128; 32 * 16 * 3], 32, 16)
                .unwrap();
        // TIFF IFD containing JPEGInterchangeFormat and Length, no sensor plane.
        let mut bytes = b"II\x2a\0\x08\0\0\0\x02\0".to_vec();
        for (tag, value) in [(513u16, 38u32), (514, jpeg.len() as u32)] {
            bytes.extend(tag.to_le_bytes());
            bytes.extend([4, 0, 1, 0, 0, 0]);
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 4]);
        bytes.extend(jpeg);
        fs::write(&source, &bytes).unwrap();
        let path = source.to_str().unwrap();
        for fast in [false, true] {
            let error = load_base_image_from_bytes_without_exif_persistence(
                &bytes,
                path,
                fast,
                &Default::default(),
                None,
            )
            .unwrap_err();
            assert!(
                error.to_string().starts_with("RAW_DECODE_FAILED:"),
                "{error}"
            );
        }
        write_embedded_preview(&source, &output).unwrap();
        assert_eq!(image::image_dimensions(&output).unwrap(), (32, 16));
        assert!(write_embedded_preview(&source, &output).is_err());
        assert!(write_embedded_preview(&source, &source).is_err());
        assert_eq!(fs::read(source).unwrap(), bytes);
    }
}
