//! Commands that edit image sidecars.
//!
//! Saves and resets adjustments, applies auto adjustments, ratings and colour
//! labels, regenerating thumbnails and syncing XMP where enabled.

use crate::AppState;
use crate::app_settings::load_settings;
use crate::formats::{is_raw_file, is_supported_image_file};
use crate::gpu_processing;
use crate::image_loader;
use crate::image_processing::ImageMetadata;
use crate::tagging::COLOR_TAG_PREFIX;
use anyhow::Result;
use image::DynamicImage;
use rayon::prelude::*;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::thread;
use tauri::AppHandle;
use tauri::Manager;
use walkdir::WalkDir;

use super::{
    add_to_thumbnail_queue, emit_thumbnail_cache_setup_error, emit_thumbnail_generated,
    generate_single_thumbnail_and_cache, increment_thumbnail_progress, parse_virtual_path,
    resolve_thumbnail_cache_dir, sync_metadata_from_xmp, sync_metadata_to_xmp,
};

pub fn resolve_lens_params_in_adjustments(
    adjustments: &mut Value,
    exif_data: &Option<HashMap<String, String>>,
    lens_db: Option<&crate::lens_correction::LensDatabase>,
) {
    if let Some(map) = adjustments.as_object_mut() {
        let mode = map
            .get("lensCorrectionMode")
            .and_then(|v| v.as_str())
            .unwrap_or_else(|| {
                if map
                    .get("lensMaker")
                    .and_then(|value| value.as_str())
                    .is_some()
                    && map
                        .get("lensModel")
                        .and_then(|value| value.as_str())
                        .is_some()
                {
                    "manual"
                } else {
                    "auto"
                }
            });

        if mode == "auto" {
            if let Some(exif) = exif_data {
                let exif_maker = exif.get("Make").map(|s| s.as_str()).unwrap_or("");
                let exif_model = exif.get("LensModel").map(|s| s.as_str()).unwrap_or("");
                if let Some(db) = lens_db {
                    if let Some((detected_maker, detected_model)) =
                        crate::lens_correction::find_best_lens_match(db, exif_maker, exif_model)
                    {
                        map.insert(
                            "lensMaker".to_string(),
                            serde_json::to_value(&detected_maker).unwrap(),
                        );
                        map.insert(
                            "lensModel".to_string(),
                            serde_json::to_value(&detected_model).unwrap(),
                        );
                    } else {
                        map.remove("lensMaker");
                        map.remove("lensModel");
                    }
                }
            } else {
                map.remove("lensMaker");
                map.remove("lensModel");
            }
        }

        if let Some(db) = lens_db {
            let has_valid_lens = match (
                map.get("lensMaker").and_then(|v| v.as_str()),
                map.get("lensModel").and_then(|v| v.as_str()),
            ) {
                (Some(maker), Some(model)) if !maker.is_empty() && !model.is_empty() => {
                    let mut focal_length = 50.0;
                    let mut aperture = None;
                    let mut distance = None;

                    if let Some(exif) = exif_data {
                        if let Some(fl_str) = exif
                            .get("FocalLength")
                            .or(exif.get("FocalLengthIn35mmFilm"))
                            && let Ok(fl) = fl_str.replace(" mm", "").trim().parse::<f32>()
                        {
                            focal_length = fl;
                        }
                        if let Some(ap_str) = exif.get("ApertureValue").or(exif.get("FNumber"))
                            && let Ok(ap) = ap_str.replace("f/", "").trim().parse::<f32>()
                        {
                            aperture = Some(ap);
                        }
                        if let Some(dist_str) = exif.get("SubjectDistance")
                            && let Ok(dist) = dist_str.replace(" m", "").trim().parse::<f32>()
                        {
                            distance = Some(dist);
                        }
                    }

                    if let Some(params) = crate::lens_correction::resolve_lens_params(
                        db,
                        maker,
                        model,
                        focal_length,
                        aperture,
                        distance,
                    ) {
                        map.insert(
                            "lensDistortionParams".to_string(),
                            serde_json::to_value(params).unwrap(),
                        );
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            };

            if !has_valid_lens {
                map.remove("lensDistortionParams");
            }
        }
    }
}

#[tauri::command]
pub async fn save_editor_snapshots(path: String, snapshots: Vec<Value>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_, sidecar_path) = parse_virtual_path(&path);
        crate::exif_processing::save_editor_snapshots(&sidecar_path, Value::Array(snapshots))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn save_metadata_and_update_thumbnail(
    path: String,
    adjustments: Value,
    app_handle: AppHandle,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    let (source_path, sidecar_path) = parse_virtual_path(&path);

    let mut metadata = crate::exif_processing::load_sidecar(&sidecar_path);

    let mut final_adjustments = adjustments;
    {
        let lens_db_guard = state.lens_db.lock().unwrap();
        resolve_lens_params_in_adjustments(
            &mut final_adjustments,
            &metadata.exif,
            lens_db_guard.as_deref(),
        );
    }

    metadata.adjustments = final_adjustments;

    crate::exif_processing::save_sidecar(&sidecar_path, &metadata)?;

    if let Ok(catalog_path) = crate::catalog_db::default_catalog_path(&app_handle)
        && let Ok(db) = crate::catalog_db::CatalogDb::open(&catalog_path)
        && let Ok(adj_json) = serde_json::to_string(&metadata.adjustments)
    {
        let _ = db.record_edit_revision(
            &source_path.to_string_lossy(),
            "main",
            Some("sidecar_save"),
            &adj_json,
        );
    }

    if let Ok(settings) = load_settings(app_handle.clone())
        && settings.enable_xmp_sync.unwrap_or(false)
    {
        let create_if_missing = settings.create_xmp_if_missing.unwrap_or(false);
        sync_metadata_to_xmp(&source_path, &metadata, create_if_missing);
    }

    let loaded_image_lock = state.original_image.lock().unwrap();
    let preloaded_image_option = if let Some(loaded_image) = loaded_image_lock.as_ref() {
        if loaded_image.path == path {
            Some((loaded_image.image.clone(), loaded_image.decode.clone()))
        } else {
            None
        }
    } else {
        None
    };
    drop(loaded_image_lock);

    let gpu_context = gpu_processing::get_or_init_gpu_context(&state, &app_handle).ok();
    let app_handle_clone = app_handle.clone();
    let path_clone = path.clone();

    add_to_thumbnail_queue(&state, 1, &app_handle);

    thread::spawn(move || {
        let state = app_handle_clone.state::<AppState>();
        let settings = load_settings(app_handle_clone.clone()).unwrap_or_default();

        let thumb_cache_dir = match resolve_thumbnail_cache_dir(&app_handle_clone) {
            Ok(dir) => dir,
            Err(e) => {
                log::warn!(
                    "Unable to initialize thumbnail cache directory for '{}': {}",
                    path_clone,
                    e
                );
                emit_thumbnail_cache_setup_error(&app_handle_clone, &path_clone, &e);
                increment_thumbnail_progress(&state, &app_handle_clone);
                return;
            }
        };

        let result = generate_single_thumbnail_and_cache(
            &path_clone,
            &thumb_cache_dir,
            gpu_context.as_ref(),
            preloaded_image_option
                .as_ref()
                .map(|(image, decode)| (image.as_ref(), Some(decode))),
            true,
            &app_handle_clone,
            &settings,
        );

        if let Some((thumbnail_path, rating, is_edited)) = result {
            emit_thumbnail_generated(
                &app_handle_clone,
                &path_clone,
                &thumbnail_path,
                rating,
                is_edited,
            );
        }

        increment_thumbnail_progress(&state, &app_handle_clone);
    });

    Ok(())
}

fn crop_source_dimensions(
    source: &Path,
    settings: &crate::app_settings::AppSettings,
) -> Result<[u32; 2], String> {
    let bytes = fs::read(source).map_err(|error| error.to_string())?;
    let image = image_loader::load_base_image_from_bytes_without_exif_persistence(
        &bytes,
        &source.to_string_lossy(),
        false,
        settings,
        None,
    )
    .map_err(|error| error.to_string())?;
    Ok([image.width(), image.height()])
}

#[tauri::command]
pub async fn read_crop_source_dimensions(
    path: String,
    app_handle: AppHandle,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = load_settings(app_handle).unwrap_or_default();
        let (source, _) = parse_virtual_path(&path);
        let [width, height] = crop_source_dimensions(&source, &settings)?;
        Ok(serde_json::json!({ "width": width, "height": height }))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn fit_transferred_crop(
    adjustments: &mut Value,
    mut width: u32,
    mut height: u32,
) -> Result<(), String> {
    if matches!(adjustments["orientationSteps"].as_u64(), Some(1 | 3)) {
        std::mem::swap(&mut width, &mut height);
    }
    let crop = &adjustments["crop"];
    let coordinate = |name: &str, extent: u32| {
        crop[name]
            .as_f64()
            .map(|value| value / 100.0 * f64::from(extent))
            .ok_or_else(|| format!("Invalid synchronized crop coordinate: {name}"))
    };
    let x = coordinate("x", width)?;
    let y = coordinate("y", height)?;
    let original_width = coordinate("width", width)?;
    let original_height = coordinate("height", height)?;
    let (crop_width, crop_height) = adjustments["aspectRatio"]
        .as_f64()
        .filter(|ratio| *ratio > 0.0)
        .map_or((original_width, original_height), |ratio| {
            let width = original_width.min(original_height * ratio);
            (width, width / ratio)
        });
    if crop_width < 0.5 || crop_height < 0.5 {
        return Err("Synchronized crop is smaller than one pixel".into());
    }
    adjustments["crop"] = serde_json::json!({
        "unit": "px",
        "x": x + (original_width - crop_width) / 2.0,
        "y": y + (original_height - crop_height) / 2.0,
        "width": crop_width,
        "height": crop_height,
    });
    Ok(())
}

// Partial sync and exposure matching preserve the destination's recipe version.
fn convert_units(value: &mut Value, from: u32, to: u32) {
    if (from >= 21) == (to >= 21) {
        return;
    }
    if let Some(x) = value["exposure"].as_f64() {
        value["exposure"] = Value::from((if to >= 21 { x / 0.8 } else { x * 0.8 }).clamp(-5., 5.));
    }
    if let Some(x) = value["temperature"].as_f64().filter(|t| *t > 0.) {
        let scale = crate::image_processing::WARM_SCALE;
        value["temperature"] =
            Value::from((if to >= 21 { x / scale } else { x * scale }).min(100.));
    }
    if let Some(masks) = value.get_mut("masks").and_then(Value::as_array_mut) {
        for mask in masks {
            if let Some(local) = mask.get_mut("adjustments") {
                convert_units(local, from, to);
            }
        }
    }
}

#[tauri::command]
pub async fn apply_adjustments_to_paths(
    paths: Vec<String>,
    adjustments: Value,
    source_process_version: Option<u32>,
    app_handle: AppHandle,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = load_settings(app_handle.clone()).unwrap_or_default();
        let enable_xmp_sync = settings.enable_xmp_sync.unwrap_or(false);
        let create_xmp_if_missing = settings.create_xmp_if_missing.unwrap_or(false);

        let lens_db = app_handle
            .state::<AppState>()
            .lens_db
            .lock()
            .unwrap()
            .clone();

        let transfers_crop = adjustments["crop"]["unit"].as_str() == Some("%");
        let writes = if !transfers_crop && paths.len() > 1 {
            crate::exif_processing::SidecarWrites::batch()?
        } else {
            crate::exif_processing::SidecarWrites::default()
        };
        let update_path = |path: &String| -> Result<String, String> {
            let (source, sidecar_path) = parse_virtual_path(path);
            let crop_dimensions = transfers_crop
                .then(|| crop_source_dimensions(&source, &settings))
                .transpose()
                .map_err(|error| format!("{path}: {error}"))?;

            let existing_metadata = writes
                .update_edit(&sidecar_path, |metadata| {
                    let mut new_adjustments = std::mem::take(&mut metadata.adjustments);
                    crate::image_processing::pin_process_version(&mut new_adjustments);

                    let target = crate::image_processing::process_version(&new_adjustments);
                    let mut patch = adjustments.clone();
                    let final_version = patch["processVersion"]
                        .as_u64()
                        .map_or(target, |n| n as u32);
                    convert_units(&mut new_adjustments, target, final_version);
                    if let Some(from) = source_process_version {
                        convert_units(&mut patch, from, final_version);
                    }
                    if let (Some(new_map), Some(pasted_map)) =
                        (new_adjustments.as_object_mut(), patch.as_object())
                    {
                        for (k, v) in pasted_map {
                            new_map.insert(k.clone(), v.clone());
                        }
                    }

                    if let Some([width, height]) = crop_dimensions {
                        fit_transferred_crop(&mut new_adjustments, width, height)?;
                    }

                    resolve_lens_params_in_adjustments(
                        &mut new_adjustments,
                        &metadata.exif,
                        lens_db.as_deref(),
                    );

                    metadata.adjustments = new_adjustments;
                    Ok(())
                })
                .map_err(|error| format!("{path}: {error}"))?;

            if enable_xmp_sync {
                sync_metadata_to_xmp(&source, &existing_metadata, create_xmp_if_missing);
            }
            Ok(path.clone())
        };
        // RAW dimensions are taken from the decoded, EXIF-oriented source.
        // Bound peak memory by processing one full-resolution source at a time.
        let outcomes: Vec<_> = if transfers_crop || paths.len() <= 1 {
            paths.iter().map(update_path).collect()
        } else {
            // Keep fsync waits off the global Rayon pool used by RAW decode
            // and GPU band uploads. Each job only holds sidecar metadata.
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(paths.len().min(12))
                .thread_name(|i| format!("sidecar-sync-{i}"))
                .build()
                .map_err(|e| e.to_string())?;
            pool.install(|| paths.par_iter().map(update_path).collect())
        };

        // Flush successful photos even if another target failed.
        writes.finish()?;
        let (mut paths, mut errors) = (Vec::new(), Vec::new());
        for outcome in outcomes {
            match outcome {
                Ok(path) => paths.push(path),
                Err(error) => errors.push(error),
            }
        }
        if !paths.is_empty() {
            tauri::async_runtime::spawn_blocking(move || {
                let state = app_handle.state::<AppState>();
                add_to_thumbnail_queue(&state, paths.len(), &app_handle);
                let thumb_cache_dir = match resolve_thumbnail_cache_dir(&app_handle) {
                    Ok(dir) => dir,
                    Err(e) => {
                        log::warn!("Unable to initialize thumbnail cache directory: {}", e);
                        for path in &paths {
                            emit_thumbnail_cache_setup_error(&app_handle, path, &e);
                        }
                        for _ in 0..paths.len() {
                            increment_thumbnail_progress(&state, &app_handle);
                        }
                        return;
                    }
                };

                let gpu_context = gpu_processing::get_or_init_gpu_context(&state, &app_handle).ok();

                // GPU upload itself needs Rayon. Never block its workers on the GPU lock.
                for path_str in &paths {
                    // A batch export already decodes the full RAWs. Yield background
                    // thumbnail work between photos, without holding any render lock.
                    while paths.len() > 1 && state.export_task_token.lock().unwrap().is_some() {
                        thread::sleep(std::time::Duration::from_millis(150));
                    }
                    let result = generate_single_thumbnail_and_cache(
                        path_str,
                        &thumb_cache_dir,
                        gpu_context.as_ref(),
                        None,
                        true,
                        &app_handle,
                        &settings,
                    );

                    if let Some((thumbnail_path, rating, is_edited)) = result {
                        emit_thumbnail_generated(
                            &app_handle,
                            path_str,
                            &thumbnail_path,
                            rating,
                            is_edited,
                        );
                    }

                    increment_thumbnail_progress(&state, &app_handle);
                }
            });
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!("Failed to save adjustments: {}", errors.join("; ")))
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn reset_adjustments_for_paths(
    paths: Vec<String>,
    app_handle: AppHandle,
) -> Result<(), String> {
    let state = app_handle.state::<AppState>();
    add_to_thumbnail_queue(&state, paths.len(), &app_handle);

    tauri::async_runtime::spawn_blocking(move || {
        let settings = load_settings(app_handle.clone()).unwrap_or_default();
        let enable_xmp_sync = settings.enable_xmp_sync.unwrap_or(false);
        let create_xmp_if_missing = settings.create_xmp_if_missing.unwrap_or(false);

        paths.par_iter().for_each(|path| {
            let (_, sidecar_path) = parse_virtual_path(path);

            let mut existing_metadata = crate::exif_processing::load_sidecar(&sidecar_path);

            existing_metadata.adjustments = serde_json::json!({});

            let _ = crate::exif_processing::save_sidecar(&sidecar_path, &existing_metadata);

            if enable_xmp_sync {
                let source_path = parse_virtual_path(path).0;
                sync_metadata_to_xmp(&source_path, &existing_metadata, create_xmp_if_missing);
            }
        });

        let state = app_handle.state::<AppState>();
        let thumb_cache_dir = match resolve_thumbnail_cache_dir(&app_handle) {
            Ok(dir) => dir,
            Err(e) => {
                log::warn!("Unable to initialize thumbnail cache directory: {}", e);
                for path in &paths {
                    emit_thumbnail_cache_setup_error(&app_handle, path, &e);
                }
                for _ in 0..paths.len() {
                    increment_thumbnail_progress(&state, &app_handle);
                }
                return;
            }
        };

        let gpu_context = gpu_processing::get_or_init_gpu_context(&state, &app_handle).ok();

        // GPU upload itself needs Rayon. Never block its workers on the GPU lock.
        for path_str in &paths {
            let result = generate_single_thumbnail_and_cache(
                path_str,
                &thumb_cache_dir,
                gpu_context.as_ref(),
                None,
                true,
                &app_handle,
                &settings,
            );

            if let Some((thumbnail_path, rating, is_edited)) = result {
                emit_thumbnail_generated(&app_handle, path_str, &thumbnail_path, rating, is_edited);
            }

            increment_thumbnail_progress(&state, &app_handle);
        }
    });

    Ok(())
}

fn analyze_and_commit(
    source: &Path,
    sidecar: &Path,
    settings: &crate::app_settings::AppSettings,
    batch_id: Option<uuid::Uuid>,
) -> Result<
    (
        Option<(DynamicImage, image_loader::RawDecode)>,
        ImageMetadata,
    ),
    String,
> {
    let current = crate::exif_processing::load_sidecar_checked(sidecar)?;
    // Bind a receipt to the individual file, including virtual copies. A copied
    // sidecar cannot accidentally suppress work on a different target.
    let receipt = batch_id.map(|id| {
        let mut hash = blake3::Hasher::new();
        hash.update(id.as_bytes());
        hash.update(sidecar.as_os_str().as_encoded_bytes());
        hash.finalize().to_hex().to_string()
    });
    if receipt
        .as_deref()
        .is_some_and(|id| current.extra.get("lastAutoBatch").and_then(Value::as_str) == Some(id))
    {
        return Ok((None, current));
    }
    let expected = current.adjustments;
    let raw = is_raw_file(source);
    let decode = image_loader::RawDecode::for_cache(raw, &expected, settings);
    let data = fs::read(source).map_err(|e| e.to_string())?;
    // Use the same decoded source as the editor, including the saved profile and
    // version. Don't create an EXIF sidecar for a failed or cancelled analysis.
    let image = image_loader::load_base_image_from_bytes_with_exif_persistence(
        &data,
        &source.to_string_lossy(),
        false,
        settings,
        None,
        false,
        &decode,
    )
    .map_err(|e| e.to_string())?;
    drop(data);
    let tone = crate::image_processing::auto_tone(
        &image,
        raw,
        crate::image_processing::process_version(&expected),
    );
    let metadata =
        crate::exif_processing::commit_auto_tone(sidecar, &expected, tone, receipt.as_deref())?;
    Ok((Some((image, decode)), metadata))
}

#[derive(serde::Serialize, Default)]
pub struct AutoBatchResult {
    saved: Vec<String>,
    failed: Vec<(String, String)>,
}

#[tauri::command]
pub async fn apply_auto_adjustments_to_paths(
    paths: Vec<String>,
    batch_id: Option<String>,
    app_handle: AppHandle,
) -> Result<AutoBatchResult, String> {
    let batch_id = batch_id
        .as_deref()
        .map(uuid::Uuid::parse_str)
        .transpose()
        .map_err(|err| err.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let settings = load_settings(app_handle.clone()).map_err(|e| e.to_string())?;
        let state = app_handle.state::<AppState>();
        let cache = resolve_thumbnail_cache_dir(&app_handle);
        let gpu = gpu_processing::get_or_init_gpu_context(&state, &app_handle).ok();
        let mut result = AutoBatchResult::default();
        add_to_thumbnail_queue(&state, paths.len(), &app_handle);
        // Keep at most one full-resolution frame in memory. The UI submits
        // one item at a time so stop/restart can checkpoint each successful write.
        for path in paths {
            let (source, sidecar) = parse_virtual_path(&path);
            match analyze_and_commit(&source, &sidecar, &settings, batch_id) {
                Err(error) => result.failed.push((path, error)),
                // A lost acknowledgement must not trigger any secondary writes.
                // A missing thumbnail is rebuilt on demand by the normal library queue.
                Ok((None, _)) => result.saved.push(path),
                Ok((Some((image, decode)), metadata)) => {
                    if settings.enable_xmp_sync.unwrap_or(false) {
                        sync_metadata_to_xmp(
                            &source,
                            &metadata,
                            settings.create_xmp_if_missing.unwrap_or(false),
                        );
                    }
                    match &cache {
                        Ok(dir) => {
                            if let Some((thumb, rating, edited)) =
                                generate_single_thumbnail_and_cache(
                                    &path,
                                    dir,
                                    gpu.as_ref(),
                                    Some((&image, Some(&decode))),
                                    true,
                                    &app_handle,
                                    &settings,
                                )
                            {
                                emit_thumbnail_generated(
                                    &app_handle,
                                    &path,
                                    &thumb,
                                    rating,
                                    edited,
                                );
                            }
                        }
                        Err(e) => emit_thumbnail_cache_setup_error(&app_handle, &path, e),
                    }
                    result.saved.push(path);
                }
            }
            increment_thumbnail_progress(&state, &app_handle);
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn set_color_label_for_paths(
    paths: Vec<String>,
    color: Option<String>,
    app_handle: AppHandle,
) -> Result<(), String> {
    let settings = load_settings(app_handle.clone()).unwrap_or_default();
    let enable_xmp_sync = settings.enable_xmp_sync.unwrap_or(false);
    let create_xmp_if_missing = settings.create_xmp_if_missing.unwrap_or(false);

    paths.par_iter().for_each(|path| {
        let (_, sidecar_path) = parse_virtual_path(path);

        let mut metadata = crate::exif_processing::load_sidecar(&sidecar_path);

        let mut tags = metadata.tags.unwrap_or_default();
        tags.retain(|tag| !tag.starts_with(COLOR_TAG_PREFIX));

        if let Some(c) = &color
            && !c.is_empty()
        {
            tags.push(format!("{}{}", COLOR_TAG_PREFIX, c));
        }

        if tags.is_empty() {
            metadata.tags = None;
        } else {
            metadata.tags = Some(tags);
        }

        let _ = crate::exif_processing::save_sidecar(&sidecar_path, &metadata);

        if enable_xmp_sync {
            let source_path = parse_virtual_path(path).0;
            sync_metadata_to_xmp(&source_path, &metadata, create_xmp_if_missing);
        }
    });

    Ok(())
}

#[tauri::command]
pub fn set_rating_for_paths(
    paths: Vec<String>,
    rating: u8,
    app_handle: AppHandle,
) -> Result<(), String> {
    let settings = load_settings(app_handle.clone()).unwrap_or_default();
    let enable_xmp_sync = settings.enable_xmp_sync.unwrap_or(false);
    let create_xmp_if_missing = settings.create_xmp_if_missing.unwrap_or(false);

    paths.par_iter().for_each(|path| {
        let (_, sidecar_path) = parse_virtual_path(path);

        let mut metadata = crate::exif_processing::load_sidecar(&sidecar_path);

        metadata.rating = rating;

        let _ = crate::exif_processing::save_sidecar(&sidecar_path, &metadata);

        if enable_xmp_sync {
            let source_path = parse_virtual_path(path).0;
            sync_metadata_to_xmp(&source_path, &metadata, create_xmp_if_missing);
        }
    });

    Ok(())
}

#[tauri::command]
pub fn load_metadata(path: String, app_handle: AppHandle) -> Result<ImageMetadata, String> {
    let settings = load_settings(app_handle).unwrap_or_default();
    let enable_xmp_sync = settings.enable_xmp_sync.unwrap_or(false);

    let (source_path, sidecar_path) = parse_virtual_path(&path);
    let mut metadata = crate::exif_processing::load_sidecar(&sidecar_path);

    if enable_xmp_sync && sync_metadata_from_xmp(&source_path, &mut metadata) {
        let _ = crate::exif_processing::save_sidecar(&sidecar_path, &metadata);
    }

    Ok(metadata)
}

#[tauri::command]
pub fn clear_all_sidecars(root_path: String) -> Result<usize, String> {
    let root_path = Path::new(&root_path);
    if !root_path.exists() {
        return Err(format!("Root path does not exist: {}", root_path.display()));
    }

    let mut deleted_count = 0;
    let paths: Vec<PathBuf> = WalkDir::new(root_path)
        .into_iter()
        .filter_map(Result::ok)
        .map(|entry| entry.into_path())
        .filter(|path| path.is_file())
        .collect();

    for image_path in paths.iter().filter(|path| is_supported_image_file(path)) {
        deleted_count += crate::sidecar_storage::remove_sidecars(image_path)?;
    }

    // Remove orphaned legacy sidecars whose source image no longer exists.
    for path in paths {
        if let Some(extension) = path.extension()
            && (extension == "rrdata" || extension == "rrexif")
            && path.exists()
        {
            fs::remove_file(&path).map_err(|error| {
                format!(
                    "Failed to delete legacy sidecar {}: {}",
                    path.display(),
                    error
                )
            })?;
            deleted_count += 1;
        }
    }

    Ok(deleted_count)
}

#[cfg(test)]
#[test]
fn workflow_crop_transfer_respects_target_size_orientation_and_locked_ratio() {
    let mut edits = serde_json::json!({
        "orientationSteps": 1,
        "aspectRatio": 1.0,
        "crop": { "unit": "%", "x": 20.0, "y": 20.0, "width": 50.0, "height": 50.0 }
    });
    fit_transferred_crop(&mut edits, 4000, 2000).unwrap();
    assert_eq!(edits["crop"]["unit"], "px");
    assert_eq!(edits["crop"]["x"], 400.0);
    assert_eq!(edits["crop"]["y"], 1300.0);
    assert_eq!(edits["crop"]["width"], 1000.0);
    assert_eq!(edits["crop"]["height"], 1000.0);
}

#[cfg(test)]
#[test]
#[ignore = "requires local landscape and portrait RAW fixtures"]
fn workflow_real_nef_crop_transfer() {
    let source = std::env::var("RAW_EDITOR_WORKFLOW_LANDSCAPE").expect("landscape RAW fixture");
    let target = std::env::var("RAW_EDITOR_WORKFLOW_PORTRAIT").expect("portrait RAW fixture");
    let settings = crate::app_settings::AppSettings::default();
    let [source_w, source_h] = crop_source_dimensions(Path::new(&source), &settings).unwrap();
    let [target_w, target_h] = crop_source_dimensions(Path::new(&target), &settings).unwrap();
    assert!(source_w > source_h && target_w < target_h);
    let crop_width_pct = f64::from(source_h) * 100.0 / f64::from(source_w);
    let mut edits = serde_json::json!({
        "aspectRatio": 1.0,
        "crop": { "unit": "%", "x": (100.0 - crop_width_pct) / 2.0, "y": 0.0, "width": crop_width_pct, "height": 100.0 }
    });
    fit_transferred_crop(&mut edits, target_w, target_h).unwrap();
    let crop = &edits["crop"];
    let width = crop["width"].as_f64().unwrap();
    let height = crop["height"].as_f64().unwrap();
    assert_eq!(width, height);
    assert!((crop["x"].as_f64().unwrap() + width / 2.0 - f64::from(target_w) / 2.0).abs() < 0.01);
    assert!((crop["y"].as_f64().unwrap() + height / 2.0 - f64::from(target_h) / 2.0).abs() < 0.01);
    println!("Real RAW crop transfer: {source_w}x{source_h} -> {target_w}x{target_h}, {crop}");
}

#[test]
fn v21_sync_preserves_stops_and_warmth_for_mixed_versions() {
    let mut patch = serde_json::json!({"exposure":0.8,"temperature":40.0,"masks":[{"adjustments":{"exposure":-0.8,"temperature":-15}}]});
    let original = patch.clone();
    convert_units(&mut patch, 19, 21);
    assert_eq!(patch["exposure"], 1.);
    assert_eq!(patch["masks"][0]["adjustments"]["exposure"], -1.);
    assert!(patch["temperature"].as_f64().unwrap() > 75.);
    convert_units(&mut patch, 21, 19);
    assert_eq!(original, patch);
}

#[test]
fn v21_batch_checks_50_writes_and_preserves_failed_targets() {
    use crate::exif_processing::{commit_auto_tone, load_sidecar_checked, save_sidecar};
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("input.png");
    image::RgbImage::from_pixel(32, 32, image::Rgb([80, 90, 100]))
        .save(&input)
        .unwrap();
    let bad = tmp.path().join("broken.png");
    fs::write(&bad, b"not a PNG").unwrap();
    let raw = tmp.path().join("missing-profile.nef");
    fs::write(&raw, b"unreadable profile must fail before RAW decode").unwrap();
    let settings = crate::app_settings::AppSettings::default();
    let mut saved = 0;
    for n in 0..50 {
        let path = tmp.path().join(format!("photo-{n}.json"));
        let mut metadata = ImageMetadata {
            rating: 3,
            ..Default::default()
        };
        if n % 2 == 0 {
            metadata.adjustments = serde_json::json!({"processVersion":19,"tint":2});
        } else if n % 4 == 3 {
            metadata.adjustments = serde_json::json!({"processVersion":21,"tint":2});
        }
        if n == 2 {
            metadata.adjustments["dcpProfilePath"] =
                serde_json::json!(tmp.path().join("absent.dcp"));
        }
        save_sidecar(&path, &metadata).unwrap();
        if n == 3 {
            fs::write(&path, br#"{"version":999}"#).unwrap();
        }
        let original_permissions = fs::metadata(&path).unwrap().permissions();
        if n == 1 {
            let mut permissions = original_permissions.clone();
            permissions.set_readonly(true);
            fs::set_permissions(&path, permissions).unwrap();
        }
        let before = fs::read(&path).unwrap();
        let source = match n {
            0 => &bad,
            2 => &raw,
            _ => &input,
        };
        let result = analyze_and_commit(source, &path, &settings, None);
        if n <= 3 {
            let err = result.unwrap_err();
            if n == 2 {
                assert!(err.contains("absent.dcp"), "{err}");
            }
            assert_eq!(fs::read(&path).unwrap(), before);
            if n == 1 {
                assert!(err.contains("Read-only"), "{err}");
                fs::set_permissions(&path, original_permissions).unwrap();
                analyze_and_commit(&input, &path, &settings, None).unwrap();
                assert!(load_sidecar_checked(&path).unwrap().adjustments["exposure"].is_number());
            }
        } else {
            result.unwrap();
            let reopened = load_sidecar_checked(&path).unwrap();
            assert_eq!(reopened.rating, 3);
            assert!(reopened.adjustments["exposure"].is_number());
            assert_eq!(
                reopened.adjustments["processVersion"],
                match n % 4 {
                    0 | 2 => 19,
                    3 => 21,
                    _ => 26,
                }
            );
            if n % 2 == 0 {
                assert_eq!(reopened.adjustments["tint"], 2);
            }
            assert!(
                commit_auto_tone(
                    &path,
                    &metadata.adjustments,
                    serde_json::json!({"exposure":4}),
                    None
                )
                .is_err()
            );
            assert_eq!(
                load_sidecar_checked(&path).unwrap().adjustments,
                reopened.adjustments
            );
            saved += 1;
        }
    }
    assert_eq!(saved, 46);
}

#[test]
#[ignore = "requires RAW_EDITOR_FOUR_CAMERA_DIR and RAW_EDITOR_EXTRA_CAMERA_DIR"]
fn v21_batch_reopens_50_real_raw_sidecars() {
    use crate::exif_processing::{load_sidecar_checked, save_sidecar};
    let temp = tempfile::tempdir().unwrap();
    let settings = crate::app_settings::AppSettings::default();
    let mut count = 0;
    for (var, manifest, stride) in [
        (
            "RAW_EDITOR_FOUR_CAMERA_DIR",
            include_str!("../../../tests/acceptance/four-camera-raw.json"),
            7,
        ),
        (
            "RAW_EDITOR_EXTRA_CAMERA_DIR",
            include_str!("../../../tests/acceptance/four-camera-extra-40.json"),
            1,
        ),
    ] {
        let root = PathBuf::from(std::env::var_os(var).unwrap());
        let data: Value = serde_json::from_str(manifest).unwrap();
        for entry in data["samples"].as_array().unwrap().iter().step_by(stride) {
            let source = root.join(entry["relativePath"].as_str().unwrap());
            let target = temp.path().join(format!("{count}.json"));
            let legacy = count % 5 == 0;
            if legacy {
                save_sidecar(
                    &target,
                    &ImageMetadata {
                        adjustments: serde_json::json!({"processVersion":19, "tint":8}),
                        ..Default::default()
                    },
                )
                .unwrap();
            }
            let (_, result) = analyze_and_commit(&source, &target, &settings, None).unwrap();
            let reopened = load_sidecar_checked(&target).unwrap().adjustments;
            assert_eq!(result.adjustments, reopened);
            assert_eq!(reopened["processVersion"], if legacy { 19 } else { 26 });
            if legacy {
                assert_eq!(reopened["tint"], 8);
            }
            for key in [
                "exposure",
                "contrast",
                "highlights",
                "shadows",
                "whites",
                "blacks",
            ] {
                assert!(reopened[key].is_number(), "{key} missing in {reopened}");
            }
            count += 1;
            eprintln!(
                "Reopened {count}/50 {} {}",
                entry["id"], reopened["exposure"]
            );
        }
    }
    assert_eq!(count, 50);
}

#[test]
fn auto_batch_retry_acknowledges_a_committed_write_without_replaying_it() {
    use crate::exif_processing::{load_sidecar_checked, save_sidecar};
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("image.png");
    image::RgbImage::from_pixel(32, 32, image::Rgb([80, 90, 100]))
        .save(&source)
        .unwrap();
    let path = tmp.path().join("photo.rrdata");
    let settings = crate::app_settings::AppSettings::default();
    let id = Some(uuid::Uuid::new_v4());
    let (first, _) = analyze_and_commit(&source, &path, &settings, id).unwrap();
    assert!(first.is_some());
    // Simulate loss of the IPC response and a later manual edit before restart.
    let mut user_edit = load_sidecar_checked(&path).unwrap();
    user_edit.adjustments["exposure"] = serde_json::json!(-2);
    user_edit.extra.clear();
    save_sidecar(&path, &user_edit).unwrap();
    let before = fs::read(&path).unwrap();
    let (image, meta) =
        analyze_and_commit(&tmp.path().join("offline.png"), &path, &settings, id).unwrap();
    assert!(image.is_none());
    assert_eq!(meta.adjustments["exposure"], -2);
    assert_eq!(fs::read(&path).unwrap(), before);
    let copy = tmp.path().join("copy.rrdata");
    fs::copy(&path, &copy).unwrap();
    assert!(
        analyze_and_commit(&source, &copy, &settings, id)
            .unwrap()
            .0
            .is_some()
    );
    assert!(
        analyze_and_commit(&source, &path, &settings, Some(uuid::Uuid::new_v4()))
            .unwrap()
            .0
            .is_some()
    );
}
