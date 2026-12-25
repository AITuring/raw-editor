//! Real-time OS and GPU-driver memory pressure monitoring and tiered cache reclamation (`RM.6`).
//!
//! Combines:
//! - On macOS: real-time kernel/Metal memory pressure notifications via Grand Central Dispatch
//!   (`DISPATCH_SOURCE_TYPE_MEMORYPRESSURE` for `WARN` and `CRITICAL`), plus `malloc_zone_pressure_relief`.
//! - Cross-platform: lightweight `sysinfo` available-RAM sampling with cooldown and escalation hysteresis.
//!
//! Reclamation is strictly tiered and non-destructive: `AppState::original_image` is never dropped,
//! and existing export high-water GPU reclamation (`reclaim_gpu_resources_after_export`) is preserved.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{Emitter, Manager};

use crate::app_state::AppState;
use crate::gpu_processing::{
    reclaim_gpu_resources_after_export, reclaim_gpu_resources_under_pressure,
};

const MIB: u64 = 1024 * 1024;
const WARNING_MIN_AVAILABLE_BYTES: u64 = 1536 * MIB;
const CRITICAL_MIN_AVAILABLE_BYTES: u64 = 768 * MIB;
const WARNING_PERCENT_THRESHOLD: u64 = 12;
const CRITICAL_PERCENT_THRESHOLD: u64 = 6;
const POLL_INTERVAL: Duration = Duration::from_secs(5);
const RECLAIM_COOLDOWN: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MemoryPressureLevel {
    #[default]
    Normal = 0,
    Warning = 1,
    Critical = 2,
}

impl MemoryPressureLevel {
    fn from_u8(v: u8) -> Self {
        match v {
            2 => Self::Critical,
            1 => Self::Warning,
            _ => Self::Normal,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryReclaimReport {
    pub level: MemoryPressureLevel,
    pub source: &'static str,
    pub decoded_cache_bytes: usize,
    pub cpu_caches_bytes: usize,
    pub gpu_bytes: usize,
    pub dropped_ai_state: bool,
}

impl MemoryReclaimReport {
    pub fn total_reclaimed_bytes(&self) -> usize {
        self.decoded_cache_bytes
            .saturating_add(self.cpu_caches_bytes)
            .saturating_add(self.gpu_bytes)
    }
}

/// Deterministic classification of OS available RAM into Normal / Warning / Critical.
pub fn classify_available_memory(available_bytes: u64, total_bytes: u64) -> MemoryPressureLevel {
    if total_bytes == 0 {
        return MemoryPressureLevel::Normal;
    }
    let critical_pct_bytes = total_bytes.saturating_mul(CRITICAL_PERCENT_THRESHOLD) / 100;
    if available_bytes < CRITICAL_MIN_AVAILABLE_BYTES || available_bytes < critical_pct_bytes {
        return MemoryPressureLevel::Critical;
    }
    let warning_pct_bytes = total_bytes.saturating_mul(WARNING_PERCENT_THRESHOLD) / 100;
    if available_bytes < WARNING_MIN_AVAILABLE_BYTES || available_bytes < warning_pct_bytes {
        return MemoryPressureLevel::Warning;
    }
    MemoryPressureLevel::Normal
}

struct CooldownGate {
    last_level: MemoryPressureLevel,
    last_reclaim_at: Option<Instant>,
    cooldown: Duration,
}

impl CooldownGate {
    fn new(cooldown: Duration) -> Self {
        Self {
            last_level: MemoryPressureLevel::Normal,
            last_reclaim_at: None,
            cooldown,
        }
    }

    fn should_reclaim(&mut self, level: MemoryPressureLevel, now: Instant) -> bool {
        if level == MemoryPressureLevel::Normal {
            self.last_level = MemoryPressureLevel::Normal;
            return false;
        }
        let escalating = level > self.last_level;
        let cooldown_elapsed = self
            .last_reclaim_at
            .is_none_or(|prev| now.saturating_duration_since(prev) >= self.cooldown);
        if escalating || cooldown_elapsed {
            self.last_level = level;
            self.last_reclaim_at = Some(now);
            true
        } else {
            false
        }
    }
}

/// Tiered non-destructive reclamation of `AppState` caches under memory pressure.
///
/// - `Normal`: no-op.
/// - `Warning`: evicts prefetched neighbor RAWs (`decoded_image_cache`) and secondary CPU caches
///   (`geometry_cache`, `thumbnail_geometry_cache`, `patch_cache`, `ai_warped_preview_cache`),
///   and runs existing high-water GPU reclamation (`reclaim_gpu_resources_after_export`).
///   Active editing caches (`original_image`, `mask_cache`, `lut_cache`, `ai_state`) stay warm.
/// - `Critical`: everything in `Warning`, plus clears `mask_cache`, `lut_cache`,
///   `full_transformed_cache`, drops cached GPU processor/input textures unconditionally,
///   drops idle `ai_state` if no AI task holds `ai_init_lock`, and nudges the OS allocator.
pub fn reclaim_app_state_under_pressure(
    state: &AppState,
    level: MemoryPressureLevel,
    source: &'static str,
) -> MemoryReclaimReport {
    let mut report = MemoryReclaimReport {
        level,
        source,
        ..Default::default()
    };
    if level == MemoryPressureLevel::Normal {
        return report;
    }

    // Tier 1 (Warning & Critical): evict prefetched neighbor RAWs and secondary CPU caches.
    if let Ok(mut decoded) = state.decoded_image_cache.lock() {
        report.decoded_cache_bytes = decoded.current_bytes();
        decoded.clear();
    }
    if let Ok(mut geom) = state.geometry_cache.lock() {
        report.cpu_caches_bytes = report.cpu_caches_bytes.saturating_add(geom.current_bytes());
        geom.clear();
    }
    if let Ok(mut thumb_geom) = state.thumbnail_geometry_cache.lock() {
        report.cpu_caches_bytes = report
            .cpu_caches_bytes
            .saturating_add(thumb_geom.current_bytes());
        thumb_geom.clear();
    }
    if let Ok(mut patches) = state.patch_cache.lock() {
        report.cpu_caches_bytes = report
            .cpu_caches_bytes
            .saturating_add(patches.current_bytes());
        patches.clear();
    }
    if let Ok(mut ai_proxy) = state.ai_warped_preview_cache.lock()
        && let Some((_, img, _)) = ai_proxy.take()
    {
        report.cpu_caches_bytes = report.cpu_caches_bytes.saturating_add(img.as_bytes().len());
    }

    // Tier 2 (Critical only): drop remaining rebuildable caches and idle ONNX sessions.
    if level == MemoryPressureLevel::Critical {
        if let Ok(mut masks) = state.mask_cache.lock() {
            report.cpu_caches_bytes = report
                .cpu_caches_bytes
                .saturating_add(masks.current_bytes());
            masks.clear();
        }
        if let Ok(mut luts) = state.lut_cache.lock() {
            report.cpu_caches_bytes = report.cpu_caches_bytes.saturating_add(luts.current_bytes());
            luts.clear();
        }
        if let Ok(mut full_transformed) = state.full_transformed_cache.lock()
            && let Some((_, img, _)) = full_transformed.take()
        {
            // Only count bytes if this transformed image is not sharing the original Arc.
            let shares_original = state
                .original_image
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|orig| Arc::ptr_eq(&orig.image, &img)))
                .unwrap_or(false);
            if !shares_original {
                report.cpu_caches_bytes =
                    report.cpu_caches_bytes.saturating_add(img.as_bytes().len());
            }
        }
        // Only drop AI sessions if no AI init/inference currently holds the init lock.
        if let Ok(_init_guard) = state.ai_init_lock.try_lock()
            && let Ok(mut ai_guard) = state.ai_state.lock()
            && ai_guard.take().is_some()
        {
            report.dropped_ai_state = true;
        }
    }

    // GPU reclamation: preserve high-water gate at Warning; force release at Critical.
    let gpu_context = state.gpu_context.lock().ok().and_then(|g| g.clone());
    if let Some(context) = gpu_context {
        report.gpu_bytes = match level {
            MemoryPressureLevel::Warning => reclaim_gpu_resources_after_export(&context, state),
            MemoryPressureLevel::Critical => reclaim_gpu_resources_under_pressure(&context, state),
            MemoryPressureLevel::Normal => 0,
        };
    }

    #[cfg(target_os = "macos")]
    if level == MemoryPressureLevel::Critical {
        macos_dispatch::relieve_malloc_zones();
    }

    if report.total_reclaimed_bytes() > 0 || report.dropped_ai_state {
        log::warn!(
            "Memory pressure ({:?}, source={}): reclaimed decoded={} MiB, cpu_caches={} MiB, gpu={} MiB, dropped_ai={}",
            report.level,
            report.source,
            report.decoded_cache_bytes / (1024 * 1024),
            report.cpu_caches_bytes / (1024 * 1024),
            report.gpu_bytes / (1024 * 1024),
            report.dropped_ai_state,
        );
    }

    report
}

struct PressureSignal {
    pending_level: AtomicU8,
    wake_lock: Mutex<()>,
    wake_cvar: Condvar,
}

impl PressureSignal {
    fn new() -> Self {
        Self {
            pending_level: AtomicU8::new(MemoryPressureLevel::Normal as u8),
            wake_lock: Mutex::new(()),
            wake_cvar: Condvar::new(),
        }
    }

    #[cfg(target_os = "macos")]
    fn notify(&self, level: MemoryPressureLevel) {
        let new_val = level as u8;
        let _ = self
            .pending_level
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |curr| {
                Some(curr.max(new_val))
            });
        if let Ok(_guard) = self.wake_lock.lock() {
            self.wake_cvar.notify_one();
        }
    }

    fn take_pending(&self) -> MemoryPressureLevel {
        MemoryPressureLevel::from_u8(
            self.pending_level
                .swap(MemoryPressureLevel::Normal as u8, Ordering::SeqCst),
        )
    }
}

static PRESSURE_SIGNAL: OnceLock<PressureSignal> = OnceLock::new();

#[cfg(target_os = "macos")]
mod macos_dispatch {
    use super::{MemoryPressureLevel, PRESSURE_SIGNAL};
    use std::ffi::c_void;

    const DISPATCH_MEMORYPRESSURE_WARN: usize = 0x2;
    const DISPATCH_MEMORYPRESSURE_CRITICAL: usize = 0x4;
    const DISPATCH_QUEUE_PRIORITY_DEFAULT: isize = 0;

    unsafe extern "C" {
        static _dispatch_source_type_memorypressure: c_void;
        fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
        fn dispatch_source_create(
            source_type: *const c_void,
            handle: usize,
            mask: usize,
            queue: *mut c_void,
        ) -> *mut c_void;
        fn dispatch_source_set_event_handler_f(
            source: *mut c_void,
            handler: extern "C" fn(*mut c_void),
        );
        fn dispatch_set_context(object: *mut c_void, context: *mut c_void);
        fn dispatch_source_get_data(source: *mut c_void) -> usize;
        fn dispatch_resume(object: *mut c_void);
        fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
    }

    extern "C" fn on_memory_pressure(source: *mut c_void) {
        // SAFETY: `source` is the live GCD memory-pressure dispatch source stored via `dispatch_set_context`.
        let flags = unsafe { dispatch_source_get_data(source) };
        let level = if (flags & DISPATCH_MEMORYPRESSURE_CRITICAL) != 0 {
            MemoryPressureLevel::Critical
        } else if (flags & DISPATCH_MEMORYPRESSURE_WARN) != 0 {
            MemoryPressureLevel::Warning
        } else {
            return;
        };
        if let Some(signal) = PRESSURE_SIGNAL.get() {
            signal.notify(level);
        }
    }

    pub fn install_gcd_memory_pressure_source() -> bool {
        // SAFETY: Registers a process-lifetime GCD memory-pressure source on the default global queue.
        // The source is intentionally leaked for the process lifetime so its callback context remains valid.
        unsafe {
            let queue = dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT, 0);
            if queue.is_null() {
                return false;
            }
            let source = dispatch_source_create(
                &_dispatch_source_type_memorypressure as *const c_void,
                0,
                DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL,
                queue,
            );
            if source.is_null() {
                return false;
            }
            dispatch_set_context(source, source);
            dispatch_source_set_event_handler_f(source, on_memory_pressure);
            dispatch_resume(source);
            true
        }
    }

    pub fn relieve_malloc_zones() {
        // SAFETY: Passing NULL requests all malloc zones to purge unused memory back to XNU.
        unsafe {
            let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}

/// Start the process-lifetime OS/driver memory pressure monitor.
/// Safe to call once during Tauri `setup`.
pub fn start_memory_pressure_monitor(app_handle: tauri::AppHandle) {
    if PRESSURE_SIGNAL.set(PressureSignal::new()).is_err() {
        return;
    }

    #[cfg(target_os = "macos")]
    {
        if macos_dispatch::install_gcd_memory_pressure_source() {
            log::info!("Installed macOS GCD real-time memory pressure monitor (WARN | CRITICAL)");
        }
    }

    let _ = std::thread::Builder::new()
        .name("memory-pressure-monitor".into())
        .spawn(move || {
            let mut sys = sysinfo::System::new();
            let mut gate = CooldownGate::new(RECLAIM_COOLDOWN);
            let Some(signal) = PRESSURE_SIGNAL.get() else {
                return;
            };

            loop {
                {
                    let guard = signal.wake_lock.lock().unwrap();
                    let _ = signal.wake_cvar.wait_timeout(guard, POLL_INTERVAL);
                }

                let os_level = signal.take_pending();
                let (level, source) = if os_level != MemoryPressureLevel::Normal {
                    (os_level, "os-dispatch")
                } else {
                    sys.refresh_memory();
                    (
                        classify_available_memory(sys.available_memory(), sys.total_memory()),
                        "sysinfo-poll",
                    )
                };

                if gate.should_reclaim(level, Instant::now()) {
                    let state = app_handle.state::<AppState>();
                    let report = reclaim_app_state_under_pressure(&state, level, source);
                    let _ = app_handle.emit("memory-pressure", &report);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::{LoadedImage, MetadataManager, ThumbnailManager};
    use crate::cache_utils::{
        BudgetedCache, DECODED_IMAGE_CACHE_MAX_BYTES, DecodedImageCache, GEOMETRY_CACHE_MAX_BYTES,
        GEOMETRY_CACHE_MAX_ENTRIES, LUT_CACHE_MAX_BYTES, LUT_CACHE_MAX_ENTRIES,
        MASK_CACHE_MAX_BYTES, MASK_CACHE_MAX_ENTRIES, PATCH_CACHE_MAX_BYTES,
        PATCH_CACHE_MAX_ENTRIES, THUMBNAIL_GEOMETRY_CACHE_MAX_BYTES,
        THUMBNAIL_GEOMETRY_CACHE_MAX_ENTRIES,
    };
    use crate::image_loader::RawDecode;
    use crate::lut_processing::Lut;
    use image::{DynamicImage, GrayImage, RgbImage};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use tokio::sync::Mutex as TokioMutex;

    fn make_test_app_state() -> AppState {
        AppState {
            window_setup_complete: AtomicBool::new(false),
            gpu_crash_flag_path: Mutex::new(None),
            original_image: Mutex::new(None),
            cached_preview: Mutex::new(None),
            gpu_context: Mutex::new(None),
            gpu_image_cache: Mutex::new(None),
            gpu_processor: Mutex::new(None),
            ai_state: Mutex::new(None),
            ai_init_lock: TokioMutex::new(()),
            export_task_token: Arc::new(Mutex::new(None)),
            hdr_result: Arc::new(Mutex::new(None)),
            panorama_result: Arc::new(Mutex::new(None)),
            image_stack_result: Arc::new(Mutex::new(None)),
            image_stack_generation: Arc::new(AtomicUsize::new(0)),
            denoise_result: Arc::new(Mutex::new(None)),
            indexing_task_handle: Mutex::new(None),
            lut_cache: Mutex::new(BudgetedCache::new(
                LUT_CACHE_MAX_ENTRIES,
                LUT_CACHE_MAX_BYTES,
            )),
            initial_file_path: Mutex::new(None),
            pending_edit_session: Mutex::new(None),
            thumbnail_cancellation_token: Arc::new(AtomicBool::new(false)),
            thumbnail_progress: Mutex::new(crate::app_state::ThumbnailProgressTracker {
                total: 0,
                completed: 0,
            }),
            preview_worker_tx: Mutex::new(None),
            analytics_worker_tx: Mutex::new(None),
            mask_cache: Mutex::new(BudgetedCache::new(
                MASK_CACHE_MAX_ENTRIES,
                MASK_CACHE_MAX_BYTES,
            )),
            patch_cache: Mutex::new(BudgetedCache::new(
                PATCH_CACHE_MAX_ENTRIES,
                PATCH_CACHE_MAX_BYTES,
            )),
            geometry_cache: Mutex::new(BudgetedCache::new(
                GEOMETRY_CACHE_MAX_ENTRIES,
                GEOMETRY_CACHE_MAX_BYTES,
            )),
            thumbnail_geometry_cache: Mutex::new(BudgetedCache::new(
                THUMBNAIL_GEOMETRY_CACHE_MAX_ENTRIES,
                THUMBNAIL_GEOMETRY_CACHE_MAX_BYTES,
            )),
            lens_db: Mutex::new(None),
            load_image_generation: Arc::new(AtomicUsize::new(0)),
            prefetch_generation: Arc::new(AtomicUsize::new(0)),
            cached_settings: Mutex::new(None),
            ai_warped_preview_cache: Mutex::new(None),
            full_transformed_cache: Mutex::new(None),
            decoded_image_cache: Mutex::new(DecodedImageCache::new(
                3,
                DECODED_IMAGE_CACHE_MAX_BYTES,
            )),
            thumbnail_manager: ThumbnailManager::new(),
            metadata_manager: MetadataManager::new(),
            disks_cache: Mutex::new(None),
            disks_cache_refreshing: AtomicBool::new(false),
        }
    }

    #[test]
    fn classifies_available_memory_thresholds_cleanly() {
        let gib = 1024 * MIB;
        assert_eq!(classify_available_memory(0, 0), MemoryPressureLevel::Normal);
        // 32 GiB machine
        assert_eq!(
            classify_available_memory(16 * gib, 32 * gib),
            MemoryPressureLevel::Normal
        );
        assert_eq!(
            classify_available_memory(3 * gib, 32 * gib),
            MemoryPressureLevel::Warning
        );
        assert_eq!(
            classify_available_memory(1500 * MIB, 32 * gib),
            MemoryPressureLevel::Critical
        );
        // 8 GiB machine
        assert_eq!(
            classify_available_memory(2 * gib, 8 * gib),
            MemoryPressureLevel::Normal
        );
        assert_eq!(
            classify_available_memory(1200 * MIB, 8 * gib),
            MemoryPressureLevel::Warning
        );
        assert_eq!(
            classify_available_memory(512 * MIB, 8 * gib),
            MemoryPressureLevel::Critical
        );
    }

    #[test]
    fn cooldown_gate_rate_limits_same_level_but_escalates_immediately() {
        let mut gate = CooldownGate::new(Duration::from_secs(10));
        let t0 = Instant::now();
        assert!(!gate.should_reclaim(MemoryPressureLevel::Normal, t0));
        assert!(gate.should_reclaim(MemoryPressureLevel::Warning, t0));
        assert!(!gate.should_reclaim(MemoryPressureLevel::Warning, t0 + Duration::from_secs(3)));
        // Escalation Warning -> Critical bypasses cooldown immediately.
        assert!(gate.should_reclaim(MemoryPressureLevel::Critical, t0 + Duration::from_secs(3)));
        assert!(!gate.should_reclaim(MemoryPressureLevel::Critical, t0 + Duration::from_secs(8)));
        assert!(gate.should_reclaim(MemoryPressureLevel::Critical, t0 + Duration::from_secs(14)));
    }

    #[test]
    fn tiered_reclamation_preserves_original_image_and_active_masks_at_warning() {
        let state = make_test_app_state();
        let orig_img = Arc::new(DynamicImage::ImageRgb8(RgbImage::new(64, 64)));
        *state.original_image.lock().unwrap() = Some(LoadedImage {
            path: "/tmp/open.arw".into(),
            image: Arc::clone(&orig_img),
            is_raw: true,
            decode: RawDecode::default(),
        });
        state.decoded_image_cache.lock().unwrap().insert(
            "/tmp/neighbor.arw".into(),
            Arc::new(DynamicImage::ImageRgb8(RgbImage::new(128, 128))),
            HashMap::new(),
        );
        state.geometry_cache.lock().unwrap().insert(
            1,
            DynamicImage::ImageRgb8(RgbImage::new(32, 32)),
            3072,
        );
        state
            .mask_cache
            .lock()
            .unwrap()
            .insert(7, Arc::new(GrayImage::new(64, 64)), 4096);
        state.lut_cache.lock().unwrap().insert(
            "film.cube".into(),
            Arc::new(Lut {
                size: 2,
                data: vec![0.0; 24],
            }),
            1024,
        );

        let warn = reclaim_app_state_under_pressure(&state, MemoryPressureLevel::Warning, "test");
        assert!(warn.decoded_cache_bytes > 0);
        assert!(warn.cpu_caches_bytes >= 3072);
        assert_eq!(state.decoded_image_cache.lock().unwrap().current_bytes(), 0);
        assert_eq!(state.geometry_cache.lock().unwrap().current_bytes(), 0);
        // Active editing caches and open photo survive Warning.
        assert_eq!(state.mask_cache.lock().unwrap().current_bytes(), 4096);
        assert_eq!(state.lut_cache.lock().unwrap().current_bytes(), 1024);
        assert!(state.original_image.lock().unwrap().is_some());

        let crit = reclaim_app_state_under_pressure(&state, MemoryPressureLevel::Critical, "test");
        assert!(crit.cpu_caches_bytes >= 4096 + 1024);
        assert_eq!(state.mask_cache.lock().unwrap().current_bytes(), 0);
        assert_eq!(state.lut_cache.lock().unwrap().current_bytes(), 0);
        // Open photo is NEVER dropped even under Critical pressure.
        assert!(state.original_image.lock().unwrap().is_some());
    }
}
