use crate::app_settings::get_cached_settings;
use crate::app_state::{AppState, LoadedImage};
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
    pub sensor_processing: u32,
}

mod source_decode;

pub(crate) use source_decode::load_base_image_from_bytes_with_exif_persistence;
pub(crate) use source_decode::raw_profile_choice;
#[cfg(test)]
use source_decode::read_embedded_icc;
use source_decode::{extract_fast_embedded_preview, settings_with_raw_profile};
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

fn render_cache_key(source: &str, profile: Option<&str>, sensor: u32) -> String {
    let mut key = decoded_cache_key(source, profile);
    if sensor != 0 {
        key.push_str(&format!("\0\0v{sensor}"));
    }
    key
}

fn saved_decode(source: &str, sidecar_path: &Path) -> (String, Option<String>, u32) {
    if !is_raw_file(source) {
        return (source.to_owned(), None, 0);
    }
    let edits = exif_processing::load_sidecar(sidecar_path).adjustments;
    let profile = raw_profile_choice(&edits);
    let sensor = crate::image_processing::sensor_version(&edits);
    (
        render_cache_key(source, profile, sensor),
        profile.map(str::to_owned),
        sensor,
    )
}

#[tauri::command]
pub fn is_image_cached(path: String, state: tauri::State<'_, AppState>) -> bool {
    let (source_path, sidecar_path) = parse_virtual_path(&path);
    let source_path_str = source_path.to_string_lossy().to_string();
    let (cache_key, _, _) = saved_decode(&source_path_str, &sidecar_path);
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
    let raw_profile = is_raw
        .then(|| raw_profile_choice(decode_edits))
        .flatten()
        .map(str::to_owned);
    let settings = if raw_profile.is_some() {
        settings_with_raw_profile(&app_settings, raw_profile.as_deref()).into_owned()
    } else {
        app_settings
    };
    let sensor_processing = if is_raw {
        crate::image_processing::sensor_version(decode_edits)
    } else {
        0
    };
    let cache_key = render_cache_key(&source_path_str, raw_profile.as_deref(), sensor_processing);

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
                            &settings,
                            cancel_token.clone(),
                            true,
                            sensor_processing,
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
                            &settings,
                            cancel_token.clone(),
                            true,
                            sensor_processing,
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
        raw_profile_choice: raw_profile.clone(),
        sensor_processing,
    });

    Ok(LoadImageResult {
        width: orig_width,
        height: orig_height,
        metadata,
        exif: exif_data,
        is_raw,
        dcp_profile_path: raw_profile,
        sensor_processing,
    })
}

const FAST_EMBEDDED_PREVIEW_MAX_EDGE: u32 = 1920;

#[tauri::command]
pub async fn load_fast_embedded_preview(
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<tauri::ipc::Response, String> {
    let (source_path, sidecar_path) = parse_virtual_path(&path);
    let source_path_str = source_path.to_string_lossy().to_string();

    if !is_raw_file(&source_path_str) || crate::file_management::is_cloud_placeholder(&source_path)
    {
        return Ok(tauri::ipc::Response::new(Vec::new()));
    }

    let (cache_key, _, _) = saved_decode(&source_path_str, &sidecar_path);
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
        let preview = match read_file_mapped(Path::new(&source_path_str)) {
            Ok(mmap) => extract_fast_embedded_preview(&mmap, &source_path_str),
            Err(_) => fs::read(&source_path_str)
                .ok()
                .and_then(|bytes| extract_fast_embedded_preview(&bytes, &source_path_str)),
        };

        let Some(img) = preview else {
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

    tokio::task::spawn_blocking(move || {
        use tauri::Manager;

        for (source_path_str, sidecar_path) in unique_sources {
            if prefetch_tracker.load(Ordering::SeqCst) != my_prefetch_gen
                || load_tracker.load(Ordering::SeqCst) != load_gen_snapshot
            {
                return;
            }

            let app_state = app_handle.state::<AppState>();
            let (cache_key, raw_profile, sensor_processing) =
                saved_decode(&source_path_str, &sidecar_path);
            let image_settings = settings_with_raw_profile(&settings, raw_profile.as_deref());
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
                    &image_settings,
                    cancel_token,
                    false,
                    sensor_processing,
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
                        &image_settings,
                        cancel_token,
                        false,
                        sensor_processing,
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
    fn raw_cache_separates_sensor_and_legacy_decodes() {
        for profile in [None, Some(""), Some("camera.dcp")] {
            assert_ne!(
                render_cache_key("sample.NEF", profile, 5),
                render_cache_key("sample.NEF", profile, 0)
            );
            assert_ne!(
                render_cache_key("sample.NEF", profile, 5),
                render_cache_key("sample.NEF", profile, 6)
            );
            assert_ne!(
                render_cache_key("sample.NEF", profile, 6),
                render_cache_key("sample.NEF", profile, 7)
            );
            assert_ne!(
                render_cache_key("sample.NEF", profile, 7),
                render_cache_key("sample.NEF", profile, 8)
            );
            assert_ne!(
                render_cache_key("sample.NEF", profile, 8),
                render_cache_key("sample.NEF", profile, 9)
            );
            assert_ne!(
                render_cache_key("sample.NEF", profile, 9),
                render_cache_key("sample.NEF", profile, 10)
            );
            assert_ne!(
                render_cache_key("sample.NEF", profile, 10),
                render_cache_key("sample.NEF", profile, 11)
            );
            assert_ne!(
                render_cache_key("sample.NEF", profile, 11),
                render_cache_key("sample.NEF", profile, 12)
            );
        }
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
