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
}

mod source_decode;

#[cfg(test)]
use source_decode::read_embedded_icc;
use source_decode::{
    extract_fast_embedded_preview, load_base_image_from_bytes_with_exif_persistence,
};
pub use source_decode::{
    load_base_image_from_bytes, load_base_image_from_bytes_without_exif_persistence,
    load_image_with_orientation,
};

mod patch_compositing;

pub use patch_compositing::{
    composite_patches_on_image, composite_patches_on_image_cow, load_and_composite,
};

#[tauri::command]
pub fn is_image_cached(path: String, state: tauri::State<'_, AppState>) -> bool {
    let (source_path, _) = parse_virtual_path(&path);
    let source_path_str = source_path.to_string_lossy().to_string();
    state
        .decoded_image_cache
        .lock()
        .unwrap()
        .get(&source_path_str)
        .is_some()
}

#[tauri::command]
pub async fn load_image(
    path: String,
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

    let metadata: ImageMetadata = crate::exif_processing::load_sidecar(&sidecar_path);

    let settings = get_cached_settings(&app_handle);

    let path_clone = source_path_str.clone();

    let cached_data = state
        .decoded_image_cache
        .lock()
        .unwrap()
        .get(&source_path_str);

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

                        let img = load_base_image_from_bytes(
                            &mmap,
                            &path_clone,
                            false,
                            &settings,
                            cancel_token.clone(),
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

                        let img = load_base_image_from_bytes(
                            &bytes,
                            &path_clone,
                            false,
                            &settings,
                            cancel_token.clone(),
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

        state.decoded_image_cache.lock().unwrap().insert(
            source_path_str.clone(),
            arc_img.clone(),
            exif_data_loaded.clone(),
        );

        (arc_img, exif_data_loaded)
    };

    if state.load_image_generation.load(Ordering::SeqCst) != my_generation {
        return Err("Load cancelled".to_string());
    }

    let is_raw = is_raw_file(&source_path_str);

    if state.load_image_generation.load(Ordering::SeqCst) != my_generation {
        return Err("Load cancelled".to_string());
    }

    let (orig_width, orig_height) = pristine_arc.dimensions();

    *state.original_image.lock().unwrap() = Some(LoadedImage {
        path,
        image: pristine_arc,
        is_raw,
    });

    Ok(LoadImageResult {
        width: orig_width,
        height: orig_height,
        metadata,
        exif: exif_data,
        is_raw,
    })
}

const FAST_EMBEDDED_PREVIEW_MAX_EDGE: u32 = 1920;

#[tauri::command]
pub async fn load_fast_embedded_preview(
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<tauri::ipc::Response, String> {
    let (source_path, _) = parse_virtual_path(&path);
    let source_path_str = source_path.to_string_lossy().to_string();

    if !is_raw_file(&source_path_str) || crate::file_management::is_cloud_placeholder(&source_path)
    {
        return Ok(tauri::ipc::Response::new(Vec::new()));
    }

    let already_cached = state
        .decoded_image_cache
        .lock()
        .unwrap()
        .get(&source_path_str)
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
        let (source_path, _) = parse_virtual_path(&raw_path);
        let source_str = source_path.to_string_lossy().to_string();
        if source_str.is_empty() || unique_sources.contains(&source_str) {
            continue;
        }
        if crate::file_management::is_cloud_placeholder(&source_path) {
            continue;
        }
        unique_sources.push(source_str);
        if unique_sources.len() >= MAX_NEIGHBOR_PREFETCH_COUNT {
            break;
        }
    }

    if unique_sources.is_empty() {
        return;
    }

    tokio::task::spawn_blocking(move || {
        use tauri::Manager;

        for source_path_str in unique_sources {
            if prefetch_tracker.load(Ordering::SeqCst) != my_prefetch_gen
                || load_tracker.load(Ordering::SeqCst) != load_gen_snapshot
            {
                return;
            }

            let app_state = app_handle.state::<AppState>();
            let already_cached = app_state
                .decoded_image_cache
                .lock()
                .unwrap()
                .get(&source_path_str)
                .is_some();
            if already_cached {
                continue;
            }

            let cancel_token = Some((prefetch_tracker.clone(), my_prefetch_gen));
            let decoded = match read_file_mapped(Path::new(&source_path_str)) {
                Ok(mmap) => load_base_image_from_bytes_without_exif_persistence(
                    &mmap,
                    &source_path_str,
                    false,
                    &settings,
                    cancel_token,
                )
                .ok()
                .map(|img| {
                    let exif = exif_processing::read_exif_data(&source_path_str, &mmap);
                    (img, exif)
                }),
                Err(_) => fs::read(&source_path_str).ok().and_then(|bytes| {
                    load_base_image_from_bytes_without_exif_persistence(
                        &bytes,
                        &source_path_str,
                        false,
                        &settings,
                        cancel_token,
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
                    source_path_str,
                    Arc::new(img),
                    exif,
                );
            }
        }
    });
}

#[cfg(test)]
mod color_profile_tests;
