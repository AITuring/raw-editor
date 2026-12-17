//! The batch export loop and the headless export entry.
//!
//! Exports the selected sources concurrently, mirrors preserved source folders
//! and reports batch progress; the headless entry runs the same loop for a
//! launch-request export session.

use crate::AppState;
use crate::exif_processing;
use crate::file_management::generate_filename_from_template;
use crate::file_management::parse_virtual_path;
use crate::file_management::read_file_mapped;
use crate::formats::is_raw_file;
use crate::gpu_processing::reclaim_gpu_resources_after_export;
use crate::hydrate_adjustments;
use crate::image_loader::RawDecode;
use crate::image_loader::composite_patches_on_image_cow;
use crate::image_loader::load_and_composite;
use crate::image_processing::get_or_init_gpu_context;
use crate::load_settings;
use image::DynamicImage;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use tauri::Emitter;
use tauri::Manager;

use super::process_and_save_streaming_export;
use super::recovery::{Decode, Item, Job, Plan, Tracking};
use super::{
    ExportAdjustmentsMode, ExportSettings, ExportTaskEventScope, ExportTaskGuard,
    default_export_bit_depth_for_format, ensure_export_not_cancelled, export_adjustments_as_lut,
    export_masks_for_image, finish_export_task, process_image_for_export, register_export_task,
    save_image_with_metadata, set_timestamps_from_exif, summarize_batch_export_results,
    supports_streaming_export,
};

fn relative_dir_is_safe(rel_dir: &Path) -> bool {
    rel_dir.components().all(|component| {
        matches!(
            component,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    })
}

#[cfg(windows)]
fn component_matches(left: std::path::Component<'_>, right: std::path::Component<'_>) -> bool {
    left.as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
}

#[cfg(not(windows))]
fn component_matches(left: std::path::Component<'_>, right: std::path::Component<'_>) -> bool {
    left == right
}

fn strip_prefix_preserving_source_case(source_path: &Path, base_path: &Path) -> Option<PathBuf> {
    let source_components: Vec<_> = source_path.components().collect();
    let base_components: Vec<_> = base_path.components().collect();

    if base_components.len() > source_components.len() {
        return None;
    }

    if !source_components
        .iter()
        .zip(base_components.iter())
        .all(|(source, base)| component_matches(*source, *base))
    {
        return None;
    }

    Some(source_components[base_components.len()..].iter().collect())
}

fn relative_export_dir_for_preserved_folders(
    source_path: &Path,
    base_origin_folders: &[String],
) -> Option<PathBuf> {
    base_origin_folders
        .iter()
        .filter_map(|base| {
            let base_path = Path::new(base);
            strip_prefix_preserving_source_case(source_path, base_path)
                .map(|rel_path| (base_path.components().count(), rel_path))
        })
        .max_by_key(|(component_count, _)| *component_count)
        .and_then(|(_, rel_path)| {
            let rel_dir = rel_path.parent().unwrap_or_else(|| Path::new(""));
            if relative_dir_is_safe(rel_dir) {
                Some(rel_dir.to_path_buf())
            } else {
                None
            }
        })
}

// One decoder and one publisher, always acquired in that order. Keep the
// decoder until the publisher is free, so a third frame cannot be admitted.
// No cross-thread image handoff or unbounded channel is needed.
#[derive(Default)]
struct RawPipeline {
    decode: Mutex<()>,
    publish: Mutex<Option<Instant>>,
}

fn pipeline_workers(count: usize, cores: usize, available_gb: f64) -> usize {
    if count >= 2 && cores >= 4 && available_gb >= 8. {
        2
    } else {
        1
    }
}

// Eligibility belongs to the queue, not to a worker ID. Either worker may
// arrive first, including while its peer is publishing the very first RAW.
struct BatchQueue<I> {
    items: I,
    active: usize,
}

impl<I: Iterator> BatchQueue<I> {
    fn take_next(&mut self, limit: impl FnOnce() -> usize) -> Option<I::Item> {
        if self.active > 1 && self.active > limit() {
            self.active -= 1;
            return None;
        }
        self.items.next()
    }
}

#[test]
fn memory_drop_retires_next_claimant_without_losing_pending_work() {
    let mut queue = BatchQueue {
        items: 0..4,
        active: 2,
    };
    assert_eq!(queue.take_next(|| pipeline_workers(4, 5, 12.)), Some(0));
    assert_eq!(queue.take_next(|| pipeline_workers(4, 5, 6.)), None);
    assert_eq!(queue.active, 1);
    for i in 1..4 {
        assert_eq!(queue.take_next(|| panic!("last worker must stay")), Some(i));
    }
    assert_eq!(queue.take_next(|| 1), None);
}

#[test]
fn concurrent_memory_rechecks_leave_one_worker_to_drain_the_batch() {
    use std::sync::Barrier;

    let queue = Mutex::new(BatchQueue {
        items: 0..50,
        active: 2,
    });
    let barrier = Barrier::new(2);
    let run = || {
        let mut claimed = vec![queue.lock().unwrap().take_next(|| 2).unwrap()];
        // Both workers are already in flight when memory drops. The first
        // recheck must retire exactly one of them, regardless of identity.
        barrier.wait();
        loop {
            let next = queue
                .lock()
                .unwrap()
                .take_next(|| pipeline_workers(50, 5, 6.));
            let Some(index) = next else { break };
            claimed.push(index);
        }
        claimed
    };
    std::thread::scope(|scope| {
        let peer = scope.spawn(run);
        let mut indices = run();
        let other = peer.join().unwrap();
        assert_eq!(indices.len().min(other.len()), 1);
        indices.extend(other);
        indices.sort_unstable();
        assert_eq!(indices, (0..50).collect::<Vec<_>>());
    });
}

#[test]
fn pipeline_bounds_work_and_reserves_memory() {
    assert_eq!(pipeline_workers(50, 5, 8.), 2);
    assert_eq!(pipeline_workers(50, 3, 32.), 1);
    assert_eq!(pipeline_workers(50, 8, 7.9), 1);
    assert_eq!(pipeline_workers(1, 10, 64.), 1);
    assert_eq!(pipeline_workers(50, 32, 128.), 2);
}

// Resize runs after decoding. Even a small JPEG can need the full Bayer,
// demosaiced float image, denoise buffers and GPU staging at the same time.
fn export_parallelism(count: usize, cores: usize, available_gb: f64, raw: bool) -> usize {
    // RAW decoders already use the full Rayon pool internally. Avoid
    // interleaving two large frames on small pools or when the two inputs,
    // scratch and GPU uploads would leave little room for the editor.
    let (gb_per_job, cap) = if raw {
        (12., (cores / 4).clamp(1, 2))
    } else {
        (4., 4)
    };
    let jobs = (available_gb / gb_per_job) as usize;
    jobs.min(count).min(cores).clamp(1, cap)
}

#[test]
fn raw_export_limits_simultaneous_full_resolution_decodes() {
    assert_eq!(export_parallelism(50, 10, 0., true), 1);
    assert_eq!(export_parallelism(50, 10, 23., true), 1);
    assert_eq!(export_parallelism(50, 5, 32., true), 1);
    assert_eq!(export_parallelism(50, 8, 24., true), 2);
    assert_eq!(export_parallelism(50, 1, 32., true), 1);
    assert_eq!(export_parallelism(50, 10, 32., true), 2);
    assert_eq!(export_parallelism(50, 10, 32., false), 4);
    assert_eq!(export_parallelism(1, 10, 32., false), 1);
}

// Reserve in selection order, before concurrent encoders can race to persist
// two equal stems from different folders. Keep explicit single-file saves intact.
fn reserve_output_path(reserved: &mut HashSet<String>, requested: PathBuf) -> PathBuf {
    let mut candidate = requested.clone();
    let mut index = 2;
    while !reserved.insert(candidate.to_string_lossy().to_lowercase()) {
        let stem = requested.file_stem().unwrap_or_default().to_string_lossy();
        let extension = requested.extension().unwrap_or_default().to_string_lossy();
        candidate = requested.with_file_name(format!("{stem}_{index}.{extension}"));
        index += 1;
    }
    candidate
}

#[test]
fn repeated_batch_names_are_distinct_even_on_case_insensitive_volumes() {
    let mut used = HashSet::new();
    for (requested, expected) in [
        ("out/DSC.jpg", "out/DSC.jpg"),
        ("out/dsc_2.jpg", "out/dsc_2.jpg"),
        ("out/dsc.jpg", "out/dsc_3.jpg"),
        ("other/DSC.jpg", "other/DSC.jpg"),
    ] {
        assert_eq!(
            reserve_output_path(&mut used, requested.into()),
            Path::new(expected)
        );
    }
}

fn cancelled_before_start(
    completion: Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
) -> Result<(), String> {
    if let Some(tx) = completion {
        let _ = tx.send(Err("Export cancelled".into()));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn export_images_impl(
    paths: Vec<String>,
    output_folder_or_file: String,
    is_explicit_file_path: bool,
    base_origin_folders: Vec<String>,
    export_settings: ExportSettings,
    output_format: String,
    adjustments_mode: ExportAdjustmentsMode,
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
    completion_tx: Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
    event_scope: ExportTaskEventScope,
    tracking: Tracking,
) -> Result<(), String> {
    if paths.is_empty() {
        return Err("No images selected for export".to_owned());
    }
    if export_settings.hdr_output
        && !matches!(output_format.to_ascii_lowercase().as_str(), "jpg" | "jpeg")
    {
        return Err("HDR gain-map export requires JPEG output".to_owned());
    }
    let task_events = event_scope.events();
    let cancellation_token = register_export_task(&state.export_task_token)?;
    let task_guard = ExportTaskGuard::with_app_handle(
        Arc::clone(&state.export_task_token),
        Arc::clone(&cancellation_token),
        app_handle.clone(),
        task_events,
    );
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    if cancellation_token.load(Ordering::SeqCst) {
        return cancelled_before_start(completion_tx);
    }

    let context = match get_or_init_gpu_context(&state, &app_handle) {
        Ok(context) => context,
        Err(_) if cancellation_token.load(Ordering::SeqCst) => {
            return cancelled_before_start(completion_tx);
        }
        Err(error) => return Err(error),
    };

    if cancellation_token.load(Ordering::SeqCst) {
        return cancelled_before_start(completion_tx);
    }

    let context = Arc::new(context);
    let progress_counter = Arc::new(AtomicUsize::new(0));

    let available_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let contains_raw = paths
        .iter()
        .any(|path| is_raw_file(path.split('?').next().unwrap_or(path)));
    let available_cores = if contains_raw {
        available_cores.min(rayon::current_num_threads())
    } else {
        available_cores
    };

    let mut settings = load_settings(app_handle.clone()).unwrap_or_default();
    let planner_app = app_handle.clone();
    let mode = adjustments_mode.clone();
    let planned = tokio::task::spawn_blocking(move || -> Result<_, String> {
        if let Tracking::Resume(resumed) = tracking {
            let (job, items, only, decode) = *resumed;
            decode.restore(&mut settings);
            let selected = job.remaining(items, only)?;
            return Ok((
                Some(job),
                selected,
                settings,
                export_settings,
                output_format,
                only.is_some(),
            ));
        }
        let tracked = matches!(tracking, Tracking::New);
        let output_folder_path = Path::new(&output_folder_or_file);
        let total_paths = paths.len();
        let mut base_path_counts: HashMap<String, usize> = HashMap::new();
        let mut reserved = HashSet::with_capacity(total_paths);
        let mut items = Vec::with_capacity(total_paths);
        for (global_index, image_path_str) in paths.into_iter().enumerate() {
            let (source_path, _) = parse_virtual_path(&image_path_str);
            let path_str = &image_path_str;
            let source_str = source_path.to_string_lossy().to_string();
            let count = base_path_counts.entry(source_str.clone()).or_insert(0);
            *count += 1;
            let appearance_count = *count;

            let mut explicit_vc = None;
            if let Some(idx) = path_str.rfind("vc=") {
                let id_str = path_str[idx + 3..].split('&').next().unwrap_or("");
                if let Ok(id) = id_str.parse::<u32>() {
                    explicit_vc = Some(id);
                }
            }
            if explicit_vc.is_none() {
                let lower = path_str.to_lowercase();
                if let Some(idx) = lower.rfind("_vc") {
                    let id_str: String = lower[idx + 3..]
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    if let Ok(id) = id_str.parse::<u32>() {
                        explicit_vc = Some(id);
                    }
                }
            }
            let filename_template = export_settings
                .filename_template
                .as_deref()
                .unwrap_or("{original_filename}_edited");

            // The common original-name template needs no EXIF read.
            let file_date = if ["{YYYY}", "{MM}", "{DD}", "{hh}", "{mm}"]
                .iter()
                .any(|key| filename_template.contains(key))
            {
                exif_processing::get_creation_date_from_path(&source_path)
            } else {
                chrono::Utc::now()
            };
            let mut new_stem = generate_filename_from_template(
                filename_template,
                &source_path,
                global_index + 1,
                total_paths,
                &file_date,
            );

            if let Some(vc_id) = explicit_vc {
                new_stem = format!("{}_VC{:02}", new_stem, vc_id);
            } else if appearance_count > 1 {
                new_stem = format!("{}_VC{:02}", new_stem, appearance_count - 1);
            }

            let new_filename = format!("{}.{}", new_stem, output_format);
            let output_path = if is_explicit_file_path && total_paths == 1 {
                output_folder_path.to_path_buf()
            } else if export_settings.preserve_folders {
                if let Some(rel_dir) = relative_export_dir_for_preserved_folders(
                    source_path.as_path(),
                    &base_origin_folders,
                ) {
                    output_folder_path.join(rel_dir).join(&new_filename)
                } else {
                    output_folder_path.join(&new_filename)
                }
            } else {
                output_folder_path.join(&new_filename)
            };

            let output_path = reserve_output_path(&mut reserved, output_path);
            items.push(Item::new(image_path_str, output_path, &mode, tracked));
        }
        let plan = Plan {
            destination: if tracked {
                Some(super::recovery::Destination::capture(Path::new(
                    &output_folder_or_file,
                ))?)
            } else {
                None
            },
            folder: output_folder_or_file,
            settings: export_settings,
            format: output_format,
            items,
            decode: Decode::capture(&settings),
        };
        let job = if tracked {
            Some(Job::create(&planner_app, &plan)?)
        } else {
            None
        };
        Ok((
            job,
            plan.items.into_iter().enumerate().collect(),
            settings,
            plan.settings,
            plan.format,
            false,
        ))
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|result| result);
    let (job, items, settings, export_settings, output_format, single_retry) = match planned {
        Ok(plan) => plan,
        Err(error) => {
            finish_export_task(&state.export_task_token, &cancellation_token, |_| {
                let _ = app_handle.emit(task_events.error, &error);
            });
            return Err(error);
        }
    };
    let _export_task = tokio::spawn(async move {
        let _task_guard = task_guard;
        let total_paths = items.len();
        let streaming_raw =
            contains_raw && supports_streaming_export(&output_format, &export_settings);
        let workers = move |gb| {
            if streaming_raw {
                pipeline_workers(total_paths, available_cores, gb)
            } else {
                export_parallelism(total_paths, available_cores, gb, contains_raw)
            }
        };
        // Reading sidecars and persisting the recovery plan can take time.
        // Sample after planning, immediately before admitting the first file.
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        let available_ram_gb = sys.available_memory() as f64 / (1u64 << 30) as f64;
        let num_threads = workers(available_ram_gb);
        let pipeline = (streaming_raw && num_threads > 1).then(|| Arc::new(RawPipeline::default()));
        log::info!(
            "Batch export: {available_cores} cores, {available_ram_gb:.1} GiB available, {num_threads} workers, pipelined={}",
            pipeline.is_some()
        );
        // Keep each worker on one blocking thread for the batch. This
        // reuses allocator arenas instead of moving large RAW allocations
        // between unrelated Tokio threads on every photo.
        let queue = Arc::new(Mutex::new(BatchQueue {
            items: items.into_iter(),
            active: num_threads,
        }));
        // Join order is unrelated to failure order. Keep the actual cause
        // of the pause even if an earlier file also failed independently.
        let pause_reason = Arc::new(OnceLock::<String>::new());
        let mut join_handles = Vec::new();
        for worker in 0..num_threads.min(total_paths) {
            let pipeline = pipeline.clone();
            let queue = Arc::clone(&queue);
            let pause_reason = Arc::clone(&pause_reason);
            let job = job.clone();
            let app_handle_clone = app_handle.clone();
            let context_clone = Arc::clone(&context);
            let progress_counter_clone = Arc::clone(&progress_counter);
            let export_settings = export_settings.clone();
            let output_format = output_format.clone();
            let settings = settings.clone();
            let cancellation_token_clone = Arc::clone(&cancellation_token);
            let adjustments_mode = adjustments_mode.clone();
            let progress_event = task_events.progress;
            let handle = tokio::task::spawn_blocking(move || {
                #[cfg(target_os = "macos")]
                let _activity = super::activity::ExportActivity::begin();
                let mut completed = Vec::new();
                let mut memory = sysinfo::System::new();
                while !cancellation_token_clone.load(Ordering::SeqCst)
                    && pause_reason.get().is_none()
                {
                    let mut decoding = pipeline.as_ref().map(|p| p.decode.lock().unwrap());
                    let mut publishing = None;
                    if pause_reason.get().is_some()
                        || cancellation_token_clone.load(Ordering::SeqCst)
                    {
                        break;
                    }
                    let next = {
                        let mut queue = queue.lock().unwrap();
                        let first = queue.items.len() == total_paths;
                        let active = queue.active;
                        queue.take_next(|| {
                            if first || !contains_raw {
                                return active;
                            }
                            memory.refresh_memory();
                            let free_gb = memory.available_memory() as f64 / (1u64 << 30) as f64;
                            // Exercise the post-start pressure path in an isolated
                            // desktop test without exhausting the host's memory.
                            #[cfg(debug_assertions)]
                            let free_gb = std::env::var("RAW_EDITOR_TEST_EXPORT_RECHECK_MIB")
                                .ok()
                                .and_then(|v| v.parse::<u32>().ok())
                                .map_or(free_gb, |mib| free_gb.min(f64::from(mib) / 1024.));
                            let limit = workers(free_gb);
                            if limit < active {
                                log::info!(
                                    "Reducing batch concurrency with {free_gb:.1} GiB available"
                                );
                            }
                            limit
                        })
                    };
                    let Some((index, mut item)) = next else {
                        break;
                    };
                    let ticket = job.as_ref().map(|j| j.ticket(index, &item));
                    let image_path_str = item.path.clone();
                    let (source_path, sidecar_path) = parse_virtual_path(&image_path_str);
                    let source_str = source_path.to_string_lossy().into_owned();
                    let output_path = item.output.clone();
                    let started = std::time::Instant::now();
                    let timing = crate::export_timing::Session::start(started);
                    let mut decoded_ms = 0;
                    let state = app_handle_clone.state::<AppState>();
                    let render = || -> Result<(), String> {
                        ensure_export_not_cancelled(&cancellation_token_clone)?;
                        if let Some(ticket) = &ticket {
                            ticket.check_destination()?;
                            item.check()?;
                        }
                        if export_settings.preserve_folders
                            && let Some(dir) = output_path.parent()
                            && !dir.as_os_str().is_empty()
                        {
                            fs::create_dir_all(dir)
                                .map_err(|e| format!("{}: {e}", dir.display()))?;
                        }
                        let source_path_str = source_str;

                        let is_current_edit = adjustments_mode.is_active_edit(&image_path_str);

                        let mut js_adjustments = if let Some(edits) = item.edits.take() {
                            edits
                        } else {
                            match &adjustments_mode {
                                ExportAdjustmentsMode::UseSidecars {
                                    active_adjustments, ..
                                } => {
                                    if is_current_edit {
                                        if let Some(adj) = active_adjustments {
                                            adj.clone()
                                        } else {
                                            crate::exif_processing::load_sidecar_checked(
                                                &sidecar_path,
                                            )?
                                            .adjustments
                                        }
                                    } else {
                                        crate::exif_processing::load_sidecar_checked(&sidecar_path)?
                                            .adjustments
                                    }
                                }
                                ExportAdjustmentsMode::GlobalOverride(adj) => adj.clone(),
                                ExportAdjustmentsMode::PerPathOverrides(overrides) => overrides
                                    .get(&source_path_str)
                                    .cloned()
                                    .unwrap_or_else(|| serde_json::json!({})),
                            }
                        };

                        hydrate_adjustments(&state, &mut js_adjustments);
                        let is_raw = is_raw_file(&source_path_str);
                        let extension = output_format.to_lowercase();

                        if extension == "cube" {
                            let cube_bytes = export_adjustments_as_lut(
                                &js_adjustments,
                                &source_path_str,
                                &context_clone,
                                &state,
                                &app_handle_clone,
                                &cancellation_token_clone,
                            )?;
                            ensure_export_not_cancelled(&cancellation_token_clone)?;
                            #[cfg(target_os = "android")]
                            {
                                let file_name = output_path
                                    .file_name()
                                    .and_then(|name| name.to_str())
                                    .ok_or_else(|| "Missing Android LUT file name".to_string())?;
                                crate::android_integration::save_file_bytes_to_android_downloads(
                                    file_name,
                                    "application/octet-stream",
                                    &cube_bytes,
                                )?;
                            }
                            #[cfg(not(target_os = "android"))]
                            fs::write(&output_path, cube_bytes).map_err(|e| e.to_string())?;
                            ensure_export_not_cancelled(&cancellation_token_clone)?;
                            return Ok(());
                        }

                        let export_decode =
                            RawDecode::for_cache(is_raw, &js_adjustments, &settings);
                        let active_original_arc = if is_current_edit {
                            state
                                .original_image
                                .lock()
                                .unwrap()
                                .as_ref()
                                .filter(|loaded| {
                                    loaded.path == image_path_str && loaded.decode == export_decode
                                })
                                .map(|loaded| Arc::clone(&loaded.image))
                        } else {
                            None
                        };
                        let mut base_image: Cow<'_, DynamicImage> = if let Some(orig_data_arc) =
                            active_original_arc.as_deref()
                        {
                            crate::export_timing::annotate(|p| p.cache_hit = true);
                            composite_patches_on_image_cow(orig_data_arc, &js_adjustments)
                                .map_err(|e| format!("Failed to composite AI patches: {}", e))?
                        } else {
                            let mapped = {
                                let _open = crate::export_timing::Stage::SourceOpen.enter();
                                read_file_mapped(Path::new(&source_path_str))
                            };
                            match mapped {
                                Ok(mmap) => Cow::Owned(
                                    load_and_composite(
                                        &mmap,
                                        &source_path_str,
                                        &js_adjustments,
                                        false,
                                        &settings,
                                        None,
                                    )
                                    .map_err(|e| format!("Failed to load from mmap: {}", e))?,
                                ),
                                Err(_) => {
                                    let bytes = {
                                        let _open = crate::export_timing::Stage::SourceOpen.enter();
                                        fs::read(&source_path_str).map_err(|e| e.to_string())?
                                    };
                                    Cow::Owned(
                                        load_and_composite(
                                            &bytes,
                                            &source_path_str,
                                            &js_adjustments,
                                            false,
                                            &settings,
                                            None,
                                        )
                                        .map_err(|e| format!("Failed to load from bytes: {}", e))?,
                                    )
                                }
                            }
                        };
                        ensure_export_not_cancelled(&cancellation_token_clone)?;

                        let decoded = Instant::now();
                        decoded_ms = (decoded - started).as_millis();
                        if let Some(pipeline) = &pipeline {
                            let _wait = crate::export_timing::Stage::OutputWait.enter();
                            let publisher = pipeline.publish.lock().unwrap();
                            if let Some(last) = *publisher {
                                crate::export_timing::annotate(|p| {
                                    p.overlap_us = last
                                        .min(decoded)
                                        .saturating_duration_since(started)
                                        .as_micros()
                                        as u64;
                                });
                            }
                            publishing = Some(publisher);
                            if pause_reason.get().is_some() {
                                return Ok(());
                            }
                            ensure_export_not_cancelled(&cancellation_token_clone)?;
                            drop(decoding.take());
                        }
                        let _stage = crate::export_timing::Stage::Output.enter();
                        let mut main_export_adjustments = Cow::Borrowed(&js_adjustments);
                        if export_settings.export_masks
                            && let Some(obj) = main_export_adjustments.to_mut().as_object_mut()
                        {
                            obj.insert("masks".to_string(), serde_json::json!([]));
                        }

                        if supports_streaming_export(&extension, &export_settings) {
                            process_and_save_streaming_export(
                                &source_path_str,
                                &mut base_image,
                                &main_export_adjustments,
                                &export_decode,
                                &output_path,
                                &extension,
                                &export_settings,
                                &context_clone,
                                &state,
                                is_raw,
                                &app_handle_clone,
                                ticket.as_ref(),
                                &cancellation_token_clone,
                            )?;
                        } else {
                            let (final_image, gain_map) = process_image_for_export(
                                &source_path_str,
                                &base_image,
                                &main_export_adjustments,
                                &export_decode,
                                &export_settings,
                                &context_clone,
                                &state,
                                is_raw,
                                &app_handle_clone,
                                &cancellation_token_clone,
                            )?;
                            ensure_export_not_cancelled(&cancellation_token_clone)?;
                            save_image_with_metadata(
                                &final_image,
                                gain_map.as_ref(),
                                &output_path,
                                &source_path_str,
                                &export_settings,
                                ticket.as_ref(),
                                &cancellation_token_clone,
                            )?;
                        }
                        ensure_export_not_cancelled(&cancellation_token_clone)?;

                        if export_settings.preserve_timestamps {
                            set_timestamps_from_exif(Path::new(&source_path_str), &output_path);
                        }
                        ensure_export_not_cancelled(&cancellation_token_clone)?;

                        if export_settings.export_masks {
                            export_masks_for_image(
                                &base_image,
                                &js_adjustments,
                                &export_decode,
                                &export_settings,
                                &output_path,
                                &source_path_str,
                                &context_clone,
                                &state,
                                is_raw,
                                &app_handle_clone,
                                &cancellation_token_clone,
                            )?;
                        }

                        Ok(())
                    };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(render))
                        .unwrap_or_else(|_| Err("Export worker panicked".into()));
                    // Even a decode failure must wait for earlier publication.
                    // If storage was lost, leave this prefetched entry pending.
                    if publishing.is_none()
                        && let Some(pipeline) = &pipeline
                    {
                        publishing = Some(pipeline.publish.lock().unwrap());
                    }
                    if cancellation_token_clone.load(Ordering::SeqCst)
                        || (publishing.is_some() && pause_reason.get().is_some())
                    {
                        break;
                    }
                    let result = result.map_err(|error| {
                        if let Some(ticket) = &ticket {
                            let unavailable = ticket.check_destination().err();
                            let pause =
                                unavailable.is_some() || super::recovery::storage_exhausted(&error);
                            let detail = unavailable.unwrap_or(error);
                            let message = format!("{}: {detail}", source_path.display());
                            if pause {
                                let _ = pause_reason.set(message.clone());
                            }
                            if let Err(checkpoint) = ticket.failed(&detail) {
                                let _ = pause_reason.set(checkpoint.clone());
                                return format!("{message}. {checkpoint}");
                            }
                            message
                        } else {
                            format!("{}: {error}", source_path.display())
                        }
                    });
                    let ended = std::time::Instant::now();
                    let elapsed_ms = (ended - started).as_millis();
                    if let Some(publisher) = publishing.as_mut() {
                        **publisher = Some(ended);
                    }
                    let profile = timing.finish(ended);
                    let current_progress =
                        progress_counter_clone.fetch_add(1, Ordering::SeqCst) + 1;
                    let _ = app_handle_clone.emit(
                        progress_event,
                        serde_json::json!({
                            "current": current_progress, "total": total_paths, "path": &image_path_str,
                            "elapsedMs": elapsed_ms, "decodeMs": decoded_ms, "worker": worker,
                            "profile": profile, "success": result.is_ok(), "index": index
                        }),
                    );
                    completed.push(result);
                }
                completed
            });
            join_handles.push(handle);
        }
        let mut results = Vec::new();
        for handle in join_handles {
            match handle.await {
                Ok(res) => results.extend(res),
                Err(e) => results.push(Err(format!("Thread crashed: {e}"))),
            }
        }

        let export_state = app_handle.state::<AppState>();
        reclaim_gpu_resources_after_export(&context, export_state.inner());

        let summary = summarize_batch_export_results(results);
        debug_assert!(
            summary.completed == total_paths
                || cancellation_token.load(Ordering::SeqCst)
                || !summary.errors.is_empty()
        );
        let errors = summary.errors;
        let failure = errors.first().map(|first| {
            if let Some(reason) = pause_reason.get() {
                format!(
                    "Export paused. {} photos not started. {reason}",
                    total_paths.saturating_sub(summary.completed)
                )
            } else if total_paths == 1 {
                first.clone()
            } else {
                format!("{} of {total_paths} exports failed. {first}", errors.len())
            }
        });
        if let Some(job) = job
            && failure.is_none()
            && !cancellation_token.load(Ordering::SeqCst)
            && (!single_retry || job.all_done())
            && let Err(e) = job.remove()
        {
            log::warn!("Cannot remove finished export plan: {e}");
        }
        let finalized = finish_export_task(
            &export_state.export_task_token,
            &cancellation_token,
            |cancelled| {
                if cancelled {
                    log::info!("Batch export cancelled and worker cleanup completed");
                    let _ = app_handle.emit(task_events.cancelled, ());
                    return;
                }

                for error in &errors {
                    log::error!("Export error: {}", error);
                }
                if let Some(error) = &failure {
                    let _ = app_handle.emit(task_events.error, error.clone());
                } else {
                    let _ = app_handle.emit(
                        task_events.progress,
                        serde_json::json!({ "current": total_paths, "total": total_paths, "path": "" }),
                    );
                    let _ = app_handle.emit(task_events.complete, ());
                }
            },
        );

        if !finalized {
            log::warn!("Ignoring terminal events from a stale export task");
        }

        if let Some(tx) = completion_tx {
            let result = if !finalized || cancellation_token.load(Ordering::SeqCst) {
                Err("Export cancelled".to_owned())
            } else {
                failure.map_or(Ok(()), Err)
            };
            let _ = tx.send(result);
        }
    });

    Ok(())
}

pub async fn run_headless_export(
    session: crate::launch_request::HeadlessExportSession,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    println!("Starting headless export...");
    let state = app_handle.state::<crate::AppState>();

    let source_path = std::path::Path::new(&session.source);
    if !source_path.exists() {
        return Err(format!("Source path does not exist: {}", session.source));
    }

    let mut paths = Vec::new();
    if source_path.is_dir() {
        let images = crate::file_management::list_images_recursive(
            session.source.clone(),
            app_handle.clone(),
        )?;
        paths = images.into_iter().map(|img| img.path).collect();
    } else {
        paths.push(session.source.clone());
    }

    if paths.is_empty() {
        return Err("No supported images found at the source path.".to_string());
    }

    let output_path = std::path::Path::new(&session.output);
    let is_explicit_file_path =
        paths.len() == 1 && output_path.extension().is_some() && !output_path.is_dir();

    if is_explicit_file_path {
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create output parent directory: {}", e))?;
        }
    } else {
        std::fs::create_dir_all(&session.output)
            .map_err(|e| format!("Failed to create output directory: {}", e))?;
    }

    println!("Found {} images to export. Processing...", paths.len());

    let export_settings = ExportSettings {
        bit_depth: default_export_bit_depth_for_format(&session.format),
        jpeg_quality: session.quality,
        resize: None,
        keep_metadata: session.keep_metadata,
        metadata_overrides: None,
        preserve_timestamps: true,
        strip_gps: false,
        embed_color_profile: true,
        color_space: session.color_space.clone(),
        filename_template: None,
        watermark: None,
        export_masks: false,
        preserve_folders: true,
        dpi: 300,
        output_sharpening: None,
        output_sharpening_amount: None,
        hdr_output: false,
    };

    let mut custom_adjustments = None;
    if let Some(adj_path) = &session.adjustments_override {
        let content = std::fs::read_to_string(adj_path)
            .map_err(|e| format!("Failed to read adjustments file: {}", e))?;
        let json: serde_json::Value = serde_json::from_str(&content)
            .map_err(|e| format!("Failed to parse adjustments JSON: {}", e))?;
        custom_adjustments = Some(json);
        println!(
            "Loaded custom adjustments to override sidecars from: {}",
            adj_path
        );
    }

    let (tx, rx) = tokio::sync::oneshot::channel();

    let mode = if let Some(adj) = custom_adjustments {
        ExportAdjustmentsMode::GlobalOverride(adj)
    } else {
        ExportAdjustmentsMode::UseSidecars {
            active_path: None,
            active_adjustments: None,
        }
    };

    export_images_impl(
        paths,
        session.output,
        is_explicit_file_path,
        vec![session.source],
        export_settings,
        session.format,
        mode,
        state.clone(),
        app_handle.clone(),
        Some(tx),
        ExportTaskEventScope::Standard,
        Tracking::Off,
    )
    .await?;

    match rx.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err("Export task panicked or was cancelled.".to_string()),
    }
}
