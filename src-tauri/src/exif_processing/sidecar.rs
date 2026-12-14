//! Image sidecar documents on disk.
//!
//! Reads, migrates, validates and atomically writes sidecar documents, keeps a
//! last-known-good backup and recovers a damaged primary from it.

use crate::image_processing::ImageMetadata;
use crate::image_processing::SIDECAR_SCHEMA_VERSION;
use crate::sidecar_storage::lock_sidecar;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};
use tempfile::NamedTempFile;

#[derive(Debug)]
pub(super) enum SidecarReadError {
    Io(std::io::Error),
    Json(serde_json::Error),
    Invalid(String),
    FutureVersion(u32),
}

impl std::fmt::Display for SidecarReadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Json(error) => write!(formatter, "{error}"),
            Self::Invalid(message) => formatter.write_str(message),
            Self::FutureVersion(version) => write!(
                formatter,
                "sidecar schema version {version} is newer than supported version {SIDECAR_SCHEMA_VERSION}"
            ),
        }
    }
}

pub(super) fn sidecar_backup_path(sidecar_path: &Path) -> PathBuf {
    let mut filename = sidecar_path.file_name().unwrap_or_default().to_os_string();
    filename.push(".bak");
    sidecar_path.with_file_name(filename)
}

// All private sidecars share one storage root. On macOS use ordered
// barriers for individual writes and one full device flush before acknowledging
// the group. Other platforms and single saves retain per-file sync_all.
#[derive(Default)]
pub(crate) struct SidecarWrites {
    volume: Option<fs::File>,
}

impl SidecarWrites {
    pub(crate) fn batch() -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            let volume = fs::File::open(crate::sidecar_storage::storage_root())
                .map_err(|e| e.to_string())?;
            Ok(Self {
                volume: Some(volume),
            })
        }
        #[cfg(not(target_os = "macos"))]
        Ok(Self::default())
    }

    fn sync(&self, file: &fs::File) -> std::io::Result<()> {
        #[cfg(target_os = "macos")]
        if self.volume.is_some() {
            use std::os::fd::AsRawFd;
            // SAFETY: the borrowed descriptor remains valid for this call.
            // F_BARRIERFSYNC takes no pointer argument. Unsupported filesystems
            // fall back to the ordinary full sync.
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } == 0 {
                return Ok(());
            }
        }
        file.sync_all()
    }

    fn sync_parent_dir(&self, parent: &Path) -> std::io::Result<()> {
        // Batch mode finishes with a full volume flush covering all directory
        // entries created under storage_root(). Skip per-file directory barriers.
        #[cfg(target_os = "macos")]
        if self.volume.is_some() {
            return Ok(());
        }
        #[cfg(unix)]
        self.sync(&fs::File::open(parent)?)?;
        #[cfg(not(unix))]
        let _ = parent;
        Ok(())
    }

    pub(crate) fn save(&self, path: &Path, metadata: &ImageMetadata) -> Result<(), String> {
        let _guard = lock_sidecar(path);
        save_sidecar_locked(path, metadata.clone(), WriteKind::Edit, self)
    }

    /// Single-lock read-modify-write for batch edits: avoids redundant disk
    /// reads, intermediate schema-migration flushes, and duplicate backup copies.
    pub(crate) fn update_edit<F>(&self, path: &Path, edit: F) -> Result<ImageMetadata, String>
    where
        F: FnOnce(&mut ImageMetadata) -> Result<(), String>,
    {
        let _guard = lock_sidecar(path);
        let had_primary = path.is_file();
        let mut metadata = if had_primary {
            if fs::metadata(path)
                .map_err(|e| e.to_string())?
                .permissions()
                .readonly()
            {
                return Err(format!("Read-only sidecar: {}", path.display()));
            }
            match read_sidecar_document(path) {
                Ok((current, _)) => current,
                Err(SidecarReadError::FutureVersion(version)) => {
                    return Err(format!(
                        "refusing to overwrite newer sidecar schema version {version}"
                    ));
                }
                Err(primary_error) => read_sidecar_document(&sidecar_backup_path(path))
                    .map(|(backup, _)| backup)
                    .map_err(|backup_error| {
                        format!(
                            "failed to read sidecar {} ({primary_error}); recovery backup is unavailable ({backup_error})",
                            path.display()
                        )
                    })?,
            }
        } else {
            ImageMetadata::default()
        };

        edit(&mut metadata)?;
        validate_metadata(&metadata)?;

        let json = serde_json::to_vec_pretty(&metadata).map_err(|error| error.to_string())?;
        let parent = path
            .parent()
            .ok_or_else(|| "Sidecar path has no parent directory".to_string())?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;

        // Stage and barrier-sync the new primary before rotating .bak so a
        // write failure leaves both primary and existing .bak untouched.
        let mut temporary = NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        temporary.write_all(&json).map_err(|e| e.to_string())?;
        temporary.flush().map_err(|e| e.to_string())?;
        self.sync(temporary.as_file()).map_err(|e| e.to_string())?;

        if had_primary {
            backup_existing_sidecar(path, self)?;
        }

        temporary
            .persist(path)
            .map_err(|error| error.error.to_string())?;
        self.sync_parent_dir(parent).map_err(|e| e.to_string())?;
        Ok(metadata)
    }

    pub(crate) fn finish(self) -> Result<(), String> {
        if let Some(volume) = self.volume {
            volume.sync_all().map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

fn validate_metadata(metadata: &ImageMetadata) -> Result<(), String> {
    if metadata.version != SIDECAR_SCHEMA_VERSION {
        return Err(format!(
            "cannot save sidecar schema version {}; expected {SIDECAR_SCHEMA_VERSION}",
            metadata.version
        ));
    }
    if metadata.rating > 5 {
        return Err(format!(
            "cannot save sidecar rating {}; expected 0-5",
            metadata.rating
        ));
    }
    Ok(())
}

fn backup_existing_sidecar(sidecar_path: &Path, writes: &SidecarWrites) -> Result<(), String> {
    let backup = sidecar_backup_path(sidecar_path);
    // Primary sidecars are always replaced via NamedTempFile::persist (new
    // inode), never mutated in place. Hard-linking the old inode to a unique
    // temp name and renaming over .bak avoids re-reading, re-writing, and
    // extra barrier syncs while keeping .bak on an independent inode once the
    // new primary is persisted.
    #[cfg(unix)]
    if let Some(parent) = sidecar_path.parent() {
        static LINK_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = LINK_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp_link = parent.join(format!(".bak-link-{}-{seq}", std::process::id()));
        if fs::hard_link(sidecar_path, &temp_link).is_ok() {
            match fs::rename(&temp_link, &backup) {
                Ok(()) => return Ok(()),
                Err(_) => {
                    let _ = fs::remove_file(&temp_link);
                }
            }
        }
    }
    let current = fs::read(sidecar_path).map_err(|error| error.to_string())?;
    atomic_write_bytes(&backup, &current, writes).map_err(|error| error.to_string())
}

fn atomic_write_bytes(path: &Path, bytes: &[u8], writes: &SidecarWrites) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("Sidecar path has no parent directory"))?;
    fs::create_dir_all(parent)?;

    let mut temporary = NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.flush()?;
    writes.sync(temporary.as_file())?;
    temporary.persist(path).map_err(|error| error.error)?;

    writes.sync_parent_dir(parent)?;
    Ok(())
}

pub(super) fn read_sidecar_document(
    path: &Path,
) -> Result<(ImageMetadata, bool), SidecarReadError> {
    let content = fs::read_to_string(path).map_err(SidecarReadError::Io)?;
    let mut document: serde_json::Value =
        serde_json::from_str(&content).map_err(SidecarReadError::Json)?;

    let version = match document.get("version") {
        None => 0,
        Some(version) => version.as_u64().ok_or_else(|| {
            SidecarReadError::Invalid("sidecar version must be a non-negative integer".to_string())
        })?,
    };
    let version = u32::try_from(version)
        .map_err(|_| SidecarReadError::Invalid("sidecar version is out of range".to_string()))?;
    if version > SIDECAR_SCHEMA_VERSION {
        return Err(SidecarReadError::FutureVersion(version));
    }

    let mut migrated = version != SIDECAR_SCHEMA_VERSION;
    if migrated {
        let object = document.as_object_mut().ok_or_else(|| {
            SidecarReadError::Invalid("sidecar root must be a JSON object".to_string())
        })?;
        object.insert(
            "version".to_string(),
            serde_json::Value::from(SIDECAR_SCHEMA_VERSION),
        );
    }

    let mut metadata: ImageMetadata =
        serde_json::from_value(document).map_err(SidecarReadError::Json)?;
    if metadata.rating > 5 {
        return Err(SidecarReadError::Invalid(format!(
            "sidecar rating {} is outside the supported 0-5 range",
            metadata.rating
        )));
    }
    metadata.version = SIDECAR_SCHEMA_VERSION;

    if let Some(ref mut exif_map) = metadata.exif {
        for value in exif_map.values_mut() {
            if value.len() > 500 {
                *value = truncate_large_exif(value);
                migrated = true;
            }
        }
    }

    Ok((metadata, migrated))
}

fn write_metadata_without_backup(
    sidecar_path: &Path,
    metadata: &ImageMetadata,
    writes: &SidecarWrites,
) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(metadata).map_err(|error| error.to_string())?;
    atomic_write_bytes(sidecar_path, &json, writes).map_err(|error| error.to_string())
}

pub fn save_sidecar(sidecar_path: &Path, metadata: &ImageMetadata) -> Result<(), String> {
    SidecarWrites::default().save(sidecar_path, metadata)
}

/// Commit the analysis only if the photo still has the edits we analyzed.
/// Ratings, tags and snapshots can change independently during RAW decode.
pub(crate) fn commit_auto_tone(
    path: &Path,
    expected: &serde_json::Value,
    tone: serde_json::Value,
    receipt: Option<&str>,
) -> Result<ImageMetadata, String> {
    let _guard = lock_sidecar(path);
    let mut meta = match read_sidecar_document(path) {
        Ok((meta, _)) => meta,
        Err(SidecarReadError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            ImageMetadata::default()
        }
        Err(err) => return Err(err.to_string()),
    };
    if receipt
        .is_some_and(|id| meta.extra.get("lastAutoBatch").and_then(|v| v.as_str()) == Some(id))
    {
        return Ok(meta);
    }
    if &meta.adjustments != expected {
        return Err("Photo edits changed during analysis".into());
    }
    crate::image_processing::pin_process_version(&mut meta.adjustments);
    let dest = meta
        .adjustments
        .as_object_mut()
        .ok_or("Invalid saved adjustments")?;
    dest.extend(tone.as_object().ok_or("Invalid tone result")?.clone());
    // One atomic document covers both the result and its acknowledgement.
    if let Some(id) = receipt {
        meta.extra.insert("lastAutoBatch".into(), id.into());
    }
    save_sidecar_locked(
        path,
        meta.clone(),
        WriteKind::Edit,
        &SidecarWrites::default(),
    )?;
    Ok(meta)
}

pub fn save_editor_snapshots(
    sidecar_path: &Path,
    snapshots: serde_json::Value,
) -> Result<(), String> {
    let _write_guard = lock_sidecar(sidecar_path);

    let mut metadata = match read_sidecar_document(sidecar_path) {
        Ok((metadata, _)) => metadata,
        Err(SidecarReadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            ImageMetadata::default()
        }
        Err(SidecarReadError::FutureVersion(version)) => {
            return Err(format!(
                "refusing to overwrite newer sidecar schema version {version}"
            ));
        }
        Err(primary_error) => read_sidecar_document(&sidecar_backup_path(sidecar_path))
            .map(|(metadata, _)| metadata)
            .map_err(|backup_error| format!("{primary_error}; sidecar backup: {backup_error}"))?,
    };
    metadata.extra.insert("editorSnapshots".into(), snapshots);
    save_sidecar_locked(
        sidecar_path,
        metadata,
        WriteKind::Snapshots,
        &SidecarWrites::default(),
    )
}

#[derive(PartialEq)]
enum WriteKind {
    Edit,
    Snapshots,
    ExifCache,
}

// Decoding a thumbnail or export may finish after a sync. Merge just the
// EXIF cache into the latest document while holding the same per-photo lock.
pub(super) fn cache_exif(
    path: &Path,
    exif: std::collections::HashMap<String, String>,
) -> Result<(), String> {
    let _guard = lock_sidecar(path);
    let mut metadata = match read_sidecar_document(path) {
        Ok((current, _)) => current,
        Err(SidecarReadError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            ImageMetadata::default()
        }
        Err(e) => return Err(e.to_string()),
    };
    if metadata.exif.as_ref() == Some(&exif) {
        return Ok(());
    }
    metadata.exif = Some(exif);
    save_sidecar_locked(
        path,
        metadata,
        WriteKind::ExifCache,
        &SidecarWrites::default(),
    )
}

// The write lock covers both reading the latest snapshot list and replacing the
// sidecar. Ordinary edits may have read metadata before a snapshot was saved.
fn save_sidecar_locked(
    sidecar_path: &Path,
    mut metadata: ImageMetadata,
    kind: WriteKind,
    writes: &SidecarWrites,
) -> Result<(), String> {
    validate_metadata(&metadata)?;

    if sidecar_path.is_file() {
        // On Unix, atomic replacement can succeed even when the file itself is read-only.
        if fs::metadata(sidecar_path)
            .map_err(|e| e.to_string())?
            .permissions()
            .readonly()
        {
            return Err(format!("Read-only sidecar: {}", sidecar_path.display()));
        }
        match read_sidecar_document(sidecar_path) {
            Ok((current_metadata, _)) => {
                // Ordinary saves made after a crash must not reopen the same job.
                if let Some(id) = current_metadata.extra.get("lastAutoBatch") {
                    metadata
                        .extra
                        .entry("lastAutoBatch".to_owned())
                        .or_insert_with(|| id.clone());
                }
                if metadata.exif.is_none() {
                    metadata.exif = current_metadata.exif;
                }
                if kind != WriteKind::Snapshots {
                    match current_metadata.extra.get("editorSnapshots") {
                        Some(snapshots) => {
                            metadata
                                .extra
                                .insert("editorSnapshots".into(), snapshots.clone());
                        }
                        None => {
                            metadata.extra.remove("editorSnapshots");
                        }
                    }
                }
                // Cache fills must not rotate away the last user edit.
                let backup = sidecar_backup_path(sidecar_path);
                if kind != WriteKind::ExifCache || !backup.is_file() {
                    backup_existing_sidecar(sidecar_path, writes)?;
                }
            }
            Err(SidecarReadError::FutureVersion(version)) => {
                return Err(format!(
                    "refusing to overwrite newer sidecar schema version {version}"
                ));
            }
            Err(_) => {
                // Preserve the last known-good backup when the primary is already damaged.
            }
        }
    }

    write_metadata_without_backup(sidecar_path, &metadata, writes)
}

pub fn truncate_large_exif(value: &str) -> String {
    if value.len() <= 500 {
        return value.to_string();
    }

    let mut start_idx = 200;
    while !value.is_char_boundary(start_idx) {
        start_idx -= 1;
    }

    let mut end_idx = value.len() - 200;
    while !value.is_char_boundary(end_idx) {
        end_idx += 1;
    }

    if start_idx < end_idx {
        let start_str = &value[..start_idx];
        let end_str = &value[end_idx..];
        return format!("{}...{}", start_str, end_str);
    }

    value.to_string()
}

pub fn load_sidecar_checked(sidecar_path: &Path) -> Result<ImageMetadata, String> {
    if !sidecar_path.try_exists().map_err(|e| e.to_string())? {
        return Ok(ImageMetadata::default());
    }

    match read_sidecar_document(sidecar_path) {
        Ok((metadata, migrated)) => {
            if migrated {
                save_sidecar(sidecar_path, &metadata)?;
                log::info!("Migrated sidecar to schema 1: {}", sidecar_path.display());
            }
            Ok(metadata)
        }
        Err(SidecarReadError::FutureVersion(version)) => Err(format!(
            "sidecar schema version {version} is newer than supported version {SIDECAR_SCHEMA_VERSION}"
        )),
        Err(primary_error) => {
            let _write_guard = lock_sidecar(sidecar_path);
            // Another writer may already have repaired or upgraded the document.
            match read_sidecar_document(sidecar_path) {
                Ok((current, _)) => return Ok(current),
                Err(error @ SidecarReadError::FutureVersion(_)) => return Err(error.to_string()),
                Err(_) => {}
            }
            let backup_path = sidecar_backup_path(sidecar_path);
            let (metadata, _) = read_sidecar_document(&backup_path).map_err(|backup_error| {
                format!(
                    "failed to read sidecar {} ({primary_error}); recovery backup {} is unavailable ({backup_error})",
                    sidecar_path.display(),
                    backup_path.display()
                )
            })?;

            write_metadata_without_backup(sidecar_path, &metadata, &SidecarWrites::default())?;
            log::warn!(
                "Recovered damaged sidecar {} from {}",
                sidecar_path.display(),
                backup_path.display()
            );
            Ok(metadata)
        }
    }
}

pub fn load_sidecar(sidecar_path: &Path) -> ImageMetadata {
    match load_sidecar_checked(sidecar_path) {
        Ok(metadata) => metadata,
        Err(error) => {
            log::error!("Failed to load sidecar {}: {error}", sidecar_path.display());
            ImageMetadata::default()
        }
    }
}

#[test]
fn batch_writes_keep_every_previous_revision_recoverable() {
    use rayon::prelude::*;
    let directory = tempfile::tempdir().unwrap();
    let writes = SidecarWrites {
        volume: Some(
            fs::File::open(directory.path()).unwrap_or_else(|_| tempfile::tempfile().unwrap()),
        ),
    };
    let paths: Vec<_> = (0..50)
        .map(|i| directory.path().join(format!("{i}.rrdata")))
        .collect();
    paths.par_iter().enumerate().for_each(|(i, path)| {
        let mut metadata = ImageMetadata {
            adjustments: serde_json::json!({"processVersion": 21, "exposure": 0}),
            rating: (i % 6) as u8,
            ..ImageMetadata::default()
        };
        metadata
            .extra
            .insert("fixture".into(), serde_json::json!(i));
        writes.save(path, &metadata).unwrap();
        metadata.adjustments["exposure"] = serde_json::json!(0.75);
        writes.save(path, &metadata).unwrap();
    });
    writes.finish().unwrap();
    for (i, path) in paths.iter().enumerate() {
        cache_exif(path, [("Model".to_string(), "Test".to_string())].into()).unwrap();
        let current = load_sidecar_checked(path).unwrap();
        assert_eq!(current.exif.unwrap()["Model"], "Test");
        assert_eq!(current.adjustments["exposure"], 0.75);
        assert_eq!(current.extra["fixture"], i);
        fs::write(path, b"{").unwrap();
        let recovered = load_sidecar_checked(path).unwrap();
        assert_eq!(recovered.adjustments["exposure"], 0);
        assert_eq!(recovered.extra["fixture"], i);
        assert_eq!(recovered.rating, (i % 6) as u8);
    }
}
