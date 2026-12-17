//! Desktop batches keep an immutable plan and one small receipt per file.
//! The digest goes to disk before the atomic rename. A crash on either side
//! of that rename is resolved by checking the destination, not a counter.
use super::{ExportAdjustmentsMode, ExportSettings, ExportTaskEventScope, export_images_impl};
use crate::{AppSettings, AppState, file_management::parse_virtual_path};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tauri::{AppHandle, Manager};
use tempfile::NamedTempFile;
use uuid::Uuid;

// Do not recreate a mount point on the system drive after an external
// volume disappears. Check the selected directory, not its mutable mtime.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub(super) struct Destination {
    folder: PathBuf,
    resolved: PathBuf,
    created: Option<SystemTime>,
    #[cfg(unix)]
    inode: u64,
}

impl Destination {
    pub fn capture(path: &Path) -> Result<Self, String> {
        let unavailable =
            |e: io::Error| format!("Export directory unavailable: {} ({e})", path.display());
        let meta = fs::metadata(path).map_err(unavailable)?;
        if !meta.is_dir() {
            return Err(format!("Not an export directory: {}", path.display()));
        }
        Ok(Self {
            folder: path.to_owned(),
            resolved: path.canonicalize().map_err(unavailable)?,
            created: meta.created().ok(),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(&meta),
        })
    }
    fn check(&self) -> Result<(), String> {
        if Self::capture(&self.folder)? != *self {
            return Err(format!(
                "Export directory was replaced. Reconnect the original destination: {}",
                self.folder.display()
            ));
        }
        Ok(())
    }
}

// Encoders return formatted errors across the streaming boundary. Recognise
// the native error code even when the OS message itself is localised.
pub(super) fn storage_exhausted(message: &str) -> bool {
    if message.starts_with(CHECKPOINT_FULL) {
        return true;
    }
    #[cfg(unix)]
    let codes = [libc::ENOSPC, libc::EDQUOT, libc::EFBIG];
    #[cfg(windows)]
    let codes = [39, 112, 1295];
    #[cfg(not(any(unix, windows)))]
    let codes: [i32; 0] = [];
    codes
        .iter()
        .any(|code| message.contains(&format!("(os error {code})")))
        || [
            "no space left on device",
            "disk quota exceeded",
            "disk is full",
            "file too large",
        ]
        .iter()
        .any(|text| message.to_ascii_lowercase().contains(text))
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Stamp {
    len: u64,
    modified: SystemTime,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some(Stamp {
        len: meta.len(),
        modified: meta.modified().ok()?,
    })
}

#[derive(Serialize, Deserialize)]
pub(super) struct Item {
    pub path: String,
    pub output: PathBuf,
    pub edits: Option<Value>,
    source: Option<Stamp>,
    original: Option<Stamp>,
}

impl Item {
    pub fn new(path: String, output: PathBuf, mode: &ExportAdjustmentsMode, tracked: bool) -> Self {
        let mut item = Self {
            path,
            output,
            edits: None,
            source: None,
            original: None,
        };
        if tracked {
            let (source, sidecar) = parse_virtual_path(&item.path);
            item.source = stamp(&source);
            item.original = stamp(&item.output);
            item.edits = match mode {
                ExportAdjustmentsMode::UseSidecars {
                    active_adjustments: Some(adj),
                    ..
                } if mode.is_active_edit(&item.path) => Some(adj.clone()),
                // An unreadable sidecar remains an individual error. Allow
                // loading it again after the user repairs it.
                _ => crate::exif_processing::load_sidecar_checked(&sidecar)
                    .ok()
                    .map(|v| v.adjustments),
            };
        }
        item
    }

    pub fn check(&self) -> Result<(), String> {
        if self.source.is_some() && stamp(&parse_virtual_path(&self.path).0) != self.source {
            return Err("Source is missing or has changed since the batch started".into());
        }
        check_target(&self.output, &self.original)
    }
}

fn check_target(path: &Path, original: &Option<Stamp>) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if meta.is_file() && original.is_some() && &stamp(path) == original => Ok(()),
        Ok(_) => Err(format!(
            "Destination changed or is not a regular file: {}",
            path.display()
        )),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Plan {
    #[serde(default)]
    pub destination: Option<Destination>,
    pub folder: String,
    pub settings: ExportSettings,
    pub format: String,
    pub items: Vec<Item>,
    // Only decode settings, never unrelated preferences or credentials.
    pub decode: Decode,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Decode {
    highlight: Option<f32>,
    linear: String,
    profile: Option<String>,
    color: Option<f32>,
    sharp: Option<f32>,
    other: Option<bool>,
}

impl Decode {
    pub fn capture(s: &AppSettings) -> Self {
        Self {
            highlight: s.raw_highlight_compression,
            linear: s.linear_raw_mode.clone(),
            profile: s.dcp_profile_path.clone(),
            color: s.raw_preprocessing_color_nr,
            sharp: s.raw_preprocessing_sharpening,
            other: s.apply_preprocessing_to_non_raws,
        }
    }
    pub fn restore(self, s: &mut AppSettings) {
        s.raw_highlight_compression = self.highlight;
        s.linear_raw_mode = self.linear;
        s.dcp_profile_path = self.profile;
        s.raw_preprocessing_color_nr = self.color;
        s.raw_preprocessing_sharpening = self.sharp;
        s.apply_preprocessing_to_non_raws = self.other;
    }
}

// The desktop UI uses this stable tag to distinguish the app data volume
// from the export destination without parsing localized OS messages.
const CHECKPOINT_FULL: &str = "[export-checkpoint-full]";

fn checkpoint_error(path: &Path, error: io::Error) -> String {
    let tag = match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => CHECKPOINT_FULL,
        _ => "",
    };
    format!(
        "{tag}Cannot save export checkpoint {}: {error}",
        path.display()
    )
}

fn save(path: &Path, data: &impl Serialize) -> Result<(), String> {
    let write = || -> io::Result<()> {
        let mut file = NamedTempFile::new_in(path.parent().unwrap())?;
        let mut buf = io::BufWriter::new(file.as_file_mut());
        serde_json::to_writer(&mut buf, data)?;
        io::Write::flush(&mut buf)?;
        drop(buf);
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    };
    write().map_err(|e| checkpoint_error(path, e))
}

fn digest(path: &Path) -> io::Result<String> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(fs::File::open(path)?)?;
    Ok(hasher.finalize().to_hex().to_string())
}

#[derive(Serialize, Deserialize)]
enum Receipt {
    Ready(String),
    Failed(String),
}

pub(super) struct Ticket {
    destination: Option<Destination>,
    receipt: PathBuf,
    prefix: String,
    original: Option<Stamp>,
}

impl Ticket {
    pub fn check_destination(&self) -> Result<(), String> {
        if let Some(root) = &self.destination {
            root.check()?;
        }
        Ok(())
    }

    pub fn temporary(&self, output: &Path) -> Result<NamedTempFile, String> {
        self.check_destination()?;
        let file = tempfile::Builder::new()
            .prefix(&self.prefix)
            .tempfile_in(output.parent().unwrap_or(Path::new(".")))
            .map_err(|e| e.to_string())?;
        save(
            &self.receipt.with_extension("temp"),
            &file.path().file_name().unwrap().to_string_lossy(),
        )?;
        Ok(file)
    }

    fn clear_interrupted_temp(&self, output: &Path) {
        if self.check_destination().is_ok()
            && let Some(parent) = output.parent()
            && let Ok(data) = fs::read(self.receipt.with_extension("temp"))
            && let Ok(leaf) = serde_json::from_slice::<String>(&data)
            && let Some(suffix) = leaf.strip_prefix(&self.prefix)
            && !suffix.is_empty()
            && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            let _ = fs::remove_file(parent.join(leaf));
        }
    }

    pub fn publish(&self, temp: NamedTempFile, output: &Path) -> Result<(), String> {
        self.check_destination()?;
        temp.as_file()
            .sync_data()
            .map_err(|e| format!("Cannot flush {}: {e}", output.display()))?;
        let hash = digest(temp.path()).map_err(|e| e.to_string())?;
        save(&self.receipt, &Receipt::Ready(hash))?;
        self.check_destination()?;
        check_target(output, &self.original)?;
        let result = if self.original.is_some() && output.exists() {
            temp.persist(output)
        } else {
            temp.persist_noclobber(output)
        };
        result
            .map(|_| ())
            .map_err(|e| format!("{}: {}", output.display(), e.error))
    }

    pub fn failed(&self, error: &str) -> Result<(), String> {
        save(&self.receipt, &Receipt::Failed(error.to_owned()))
    }

    fn status(&self, item: &Item) -> Status {
        let record = match fs::read(&self.receipt) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(r) => Some(r),
                Err(e) => return Status::Failed(e.to_string()),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Status::Failed(e.to_string()),
        };
        match record {
            Some(Receipt::Ready(hash))
                if item.output.is_file() && digest(&item.output).is_ok_and(|d| d == hash) =>
            {
                Status::Done
            }
            Some(Receipt::Failed(e)) => Status::Failed(e),
            _ => match item.check() {
                Ok(()) => Status::Pending,
                Err(e) => Status::Failed(e),
            },
        }
    }
}

#[derive(PartialEq, Debug)]
enum Status {
    Done,
    Pending,
    Failed(String),
}

#[derive(Serialize)]
pub struct Failure {
    index: usize,
    path: String,
    error: String,
}
#[derive(Serialize)]
pub struct Summary {
    id: Uuid,
    folder: String,
    total: usize,
    completed: usize,
    failed: Vec<Failure>,
}

#[derive(Clone)]
pub(super) struct Job {
    destination: Option<Destination>,
    root: PathBuf,
    id: Uuid,
}

fn jobs_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("export-jobs-v1"))
}

impl Job {
    fn at(dir: PathBuf, id: Uuid) -> Self {
        Self {
            destination: None,
            root: dir.join(id.to_string()),
            id,
        }
    }
    fn plan_path(&self) -> PathBuf {
        self.root.join("plan.json")
    }
    pub fn create(app: &AppHandle, plan: &Plan) -> Result<Self, String> {
        let mut job = Self::at(jobs_dir(app)?, Uuid::new_v4());
        job.destination = plan.destination.clone();
        fs::create_dir_all(&job.root).map_err(|e| checkpoint_error(&job.root, e))?;
        if let Err(e) = job.save_plan(plan) {
            let _ = job.remove();
            return Err(e);
        }
        Ok(job)
    }
    fn backup(&self) -> PathBuf {
        self.root.join("plan.backup.json")
    }
    fn save_plan(&self, plan: &Plan) -> Result<(), String> {
        // The immutable backup never shares a file with the primary.
        save(&self.backup(), plan)?;
        save(&self.plan_path(), plan)
    }
    fn load(&self) -> Result<Plan, String> {
        let read = |path: PathBuf| -> Result<Plan, String> {
            let file = fs::File::open(path).map_err(|e| e.to_string())?;
            serde_json::from_reader(io::BufReader::new(file)).map_err(|e| e.to_string())
        };
        read(self.plan_path()).or_else(|error| {
            log::warn!(
                "Cannot read export plan {}: {error}. Trying backup.",
                self.id
            );
            read(self.backup()).map_err(|_| error)
        })
    }
    pub fn ticket(&self, index: usize, item: &Item) -> Ticket {
        Ticket {
            destination: self.destination.clone(),
            receipt: self.root.join(format!("{index}.json")),
            prefix: format!(".raw-editor-{}-{index}-", self.id),
            original: item.original.clone(),
        }
    }
    fn summary(&self, plan: &Plan) -> Summary {
        let mut result = Summary {
            id: self.id,
            folder: plan.folder.clone(),
            total: plan.items.len(),
            completed: 0,
            failed: vec![],
        };
        for (index, item) in plan.items.iter().enumerate() {
            match self.ticket(index, item).status(item) {
                Status::Done => result.completed += 1,
                Status::Pending => (),
                Status::Failed(error) => result.failed.push(Failure {
                    index,
                    path: item.path.clone(),
                    error,
                }),
            }
        }
        result
    }
    pub fn remaining(
        &self,
        items: Vec<Item>,
        only: Option<usize>,
    ) -> Result<Vec<(usize, Item)>, String> {
        if let Some(root) = &self.destination {
            root.check()?;
        }
        if !self.plan_path().is_file() && !self.backup().is_file() {
            return Err("Export record no longer exists".into());
        }
        let mut result = vec![];
        for (index, item) in items.into_iter().enumerate() {
            if only.is_some_and(|i| i != index) {
                continue;
            }
            let ticket = self.ticket(index, &item);
            let status = ticket.status(&item);
            if status == Status::Done {
                continue;
            }
            if only.is_some() && !matches!(status, Status::Failed(_)) {
                continue;
            }
            ticket.clear_interrupted_temp(&item.output);
            result.push((index, item));
        }
        if only.is_some() && result.is_empty() {
            return Err("Select a failed photo to retry".into());
        }
        Ok(result)
    }
    pub fn all_done(&self) -> bool {
        self.load()
            .is_ok_and(|p| self.summary(&p).completed == p.items.len())
    }
    pub fn remove(&self) -> Result<(), String> {
        fs::remove_dir_all(&self.root).map_err(|e| e.to_string())
    }
}

pub(super) enum Tracking {
    Off,
    New,
    Resume(Box<(Job, Vec<Item>, Option<usize>, Decode)>),
}

#[tauri::command]
pub async fn list_export_jobs(app: AppHandle) -> Result<Vec<Summary>, String> {
    let dir = jobs_dir(&app)?;
    tokio::task::spawn_blocking(move || {
        let mut result = vec![];
        if !dir.exists() {
            return Ok(result);
        }
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
            let Ok(id) = Uuid::parse_str(&entry.file_name().to_string_lossy()) else {
                continue;
            };
            let job = Job::at(dir.clone(), id);
            match job.load() {
                Ok(plan) => {
                    let mut summary = job.summary(&plan);
                    if plan
                        .destination
                        .as_ref()
                        .is_some_and(|d| d.check().is_err())
                    {
                        // A different disk can contain identical file names.
                        summary.completed = 0;
                    }
                    if summary.completed < summary.total {
                        result.push(summary);
                    }
                }
                Err(e) => log::warn!("Cannot read batch {id}: {e}"),
            }
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn discard_export_job(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: Uuid,
) -> Result<(), String> {
    let job = Job::at(jobs_dir(&app)?, id);
    let slot = state.export_task_token.clone();
    tokio::task::spawn_blocking(move || {
        let active = slot.lock().unwrap();
        if active.is_some() {
            return Err("An export is already in progress".into());
        }
        let mut job = job;
        let plan = job.load()?;
        job.destination = plan.destination.clone();
        for (index, item) in plan.items.iter().enumerate() {
            job.ticket(index, item).clear_interrupted_temp(&item.output);
        }
        job.remove()
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn resume_export_job(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: Uuid,
    index: Option<usize>,
) -> Result<(), String> {
    let job = Job::at(jobs_dir(&app)?, id);
    let (mut job, plan) = tokio::task::spawn_blocking(move || job.load().map(|plan| (job, plan)))
        .await
        .map_err(|e| e.to_string())??;
    job.destination = plan.destination.clone();
    let paths = plan.items.iter().map(|i| i.path.clone()).collect();
    let (tx, rx) = tokio::sync::oneshot::channel();
    export_images_impl(
        paths,
        plan.folder,
        false,
        vec![],
        plan.settings,
        plan.format,
        ExportAdjustmentsMode::UseSidecars {
            active_path: None,
            active_adjustments: None,
        },
        state,
        app,
        Some(tx),
        ExportTaskEventScope::Standard,
        Tracking::Resume(Box::new((job, plan.items, index, plan.decode))),
    )
    .await?;
    rx.await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn fixture() -> (tempfile::TempDir, Job, Vec<Item>) {
        let dir = tempfile::tempdir().unwrap();
        let job = Job::at(dir.path().to_owned(), Uuid::new_v4());
        fs::create_dir(&job.root).unwrap();
        fs::write(job.plan_path(), "{}").unwrap();
        let items = (0..4)
            .map(|i| Item {
                path: format!("{i}.raw"),
                output: dir.path().join(format!("{i}.jpg")),
                edits: None,
                source: None,
                original: None,
            })
            .collect();
        (dir, job, items)
    }
    #[test]
    fn interruption_around_publish_and_later_output_change() {
        let (_dir, job, items) = fixture();
        let item = &items[0];
        let ticket = job.ticket(0, item);
        let mut temp = ticket.temporary(&item.output).unwrap();
        temp.write_all(b"original").unwrap();
        save(
            &ticket.receipt,
            &Receipt::Ready(digest(temp.path()).unwrap()),
        )
        .unwrap();
        assert_eq!(ticket.status(item), Status::Pending);
        ticket.publish(temp, &item.output).unwrap();
        assert_eq!(ticket.status(item), Status::Done);
        fs::write(&item.output, b"modified").unwrap();
        assert!(matches!(ticket.status(item), Status::Failed(_)));
        assert!(item.check().is_err());
        fs::remove_file(&item.output).unwrap();
        assert_eq!(ticket.status(item), Status::Pending);
    }
    #[test]
    fn retry_keeps_index_and_removes_only_its_interrupted_file() {
        let (_dir, job, items) = fixture();
        let t = job.ticket(2, &items[2]);
        t.failed("out of space").unwrap();
        job.ticket(3, &items[3]).failed("blocked").unwrap();
        let (_, temp) = t.temporary(&items[2].output).unwrap().keep().unwrap();
        let (_, other) = job
            .ticket(3, &items[3])
            .temporary(&items[3].output)
            .unwrap()
            .keep()
            .unwrap();
        let result = job.remaining(items, Some(2)).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].0, 2);
        assert!(result[0].1.output.ends_with("2.jpg"));
        assert!(!temp.exists() && other.exists());
    }
    #[test]
    fn pending_is_not_a_failure_and_late_conflicts_are_preserved() {
        let (_dir, job, items) = fixture();
        let item = &items[0];
        let t = job.ticket(0, item);
        let mut temp = t.temporary(&item.output).unwrap();
        temp.write_all(b"render").unwrap();
        fs::write(&item.output, b"other").unwrap();
        assert!(t.publish(temp, &item.output).is_err());
        assert_eq!(fs::read(&item.output).unwrap(), b"other");
        assert!(job.remaining(items, Some(1)).is_err());
    }
    #[test]
    fn missing_or_replaced_directory_pauses_until_restored() {
        let (dir, mut job, items) = fixture();
        let folder = dir.path().join("volume");
        let offline = dir.path().join("offline");
        fs::create_dir(&folder).unwrap();
        job.destination = Some(Destination::capture(&folder).unwrap());
        let ticket = job.ticket(0, &items[0]);
        fs::rename(&folder, &offline).unwrap();
        assert!(ticket.check_destination().is_err());
        fs::create_dir(&folder).unwrap();
        assert!(ticket.check_destination().is_err());
        fs::remove_dir(&folder).unwrap();
        fs::rename(&offline, &folder).unwrap();
        assert!(ticket.check_destination().is_ok());
        assert_eq!(job.remaining(items, None).unwrap().len(), 4);
    }

    #[test]
    fn unreadable_primary_keeps_immutable_plan_and_completed_receipts() {
        let (dir, job, items) = fixture();
        let plan = Plan {
            folder: dir.path().to_string_lossy().into_owned(),
            destination: Some(Destination::capture(dir.path()).unwrap()),
            items,
            format: "jpg".into(),
            decode: Decode::capture(&AppSettings::default()),
            settings: serde_json::from_value(
                serde_json::json!({"jpegQuality":91,"keepMetadata":true,"stripGps":true}),
            )
            .unwrap(),
        };
        job.save_plan(&plan).unwrap();
        let t = job.ticket(1, &plan.items[1]);
        let output = &plan.items[1].output;
        let mut temp = t.temporary(output).unwrap();
        temp.write_all(b"ok").unwrap();
        t.publish(temp, output).unwrap();
        fs::write(job.plan_path(), "{").unwrap();
        assert_eq!(job.summary(&job.load().unwrap()).completed, 1);
        fs::remove_file(job.plan_path()).unwrap();
        assert_eq!(
            job.remaining(job.load().unwrap().items, None)
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn only_full_checkpoint_storage_gets_the_app_data_warning() {
        let path = Path::new("jobs/1.json");
        for kind in [io::ErrorKind::StorageFull, io::ErrorKind::QuotaExceeded] {
            let message = checkpoint_error(path, io::Error::new(kind, "磁盘空间不足"));
            assert!(message.starts_with(CHECKPOINT_FULL));
            assert!(message.contains("磁盘空间不足"));
        }
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::FileTooLarge] {
            assert!(!checkpoint_error(path, kind.into()).contains(CHECKPOINT_FULL));
        }
    }

    #[test]
    fn recognise_storage_exhaustion_without_treating_conflicts_as_full_disks() {
        #[cfg(unix)]
        assert!(storage_exhausted(&format!(
            "encoder: {}",
            io::Error::from_raw_os_error(libc::ENOSPC)
        )));
        assert!(storage_exhausted("flush failed: Disk quota exceeded"));
        assert!(!storage_exhausted("Destination changed: file.jpg"));
    }

    #[cfg(unix)]
    #[test]
    fn unwritable_checkpoint_dir_preserves_published_outputs_and_resumes_missing() {
        use std::os::unix::fs::PermissionsExt;

        let (_dir, job, items) = fixture();
        // Publish item 0 while checkpoint storage is healthy.
        let t0 = job.ticket(0, &items[0]);
        let mut temp0 = t0.temporary(&items[0].output).unwrap();
        temp0.write_all(b"published-0").unwrap();
        t0.publish(temp0, &items[0].output).unwrap();
        assert_eq!(t0.status(&items[0]), Status::Done);

        // Prepare temp for item 1, then lock down the checkpoint directory to simulate
        // checkpoint storage failure (e.g., full or read-only app data disk) before publish.
        let t1 = job.ticket(1, &items[1]);
        let mut temp1 = t1.temporary(&items[1].output).unwrap();
        temp1.write_all(b"unpublished-1").unwrap();

        let original_mode = fs::metadata(&job.root).unwrap().permissions().mode();
        fs::set_permissions(&job.root, fs::Permissions::from_mode(0o555)).unwrap();

        // Publish for item 1 must fail before touching the target path, and new temps
        // for item 2 must also fail cleanly.
        let publish_err = t1.publish(temp1, &items[1].output).unwrap_err();
        assert!(publish_err.contains("Cannot save export checkpoint"));
        assert!(!items[1].output.exists());
        assert!(
            job.ticket(2, &items[2])
                .temporary(&items[2].output)
                .is_err()
        );
        assert!(t1.failed(&publish_err).is_err());

        // Restore write permissions and verify recovery resumes only missing items (1..=3)
        // while keeping item 0 intact.
        fs::set_permissions(&job.root, fs::Permissions::from_mode(original_mode)).unwrap();
        assert_eq!(fs::read(&items[0].output).unwrap(), b"published-0");
        assert_eq!(t0.status(&items[0]), Status::Done);
        assert_eq!(t1.status(&items[1]), Status::Pending);
        let remaining = job.remaining(items, None).unwrap();
        let indices: Vec<usize> = remaining.iter().map(|(i, _)| *i).collect();
        assert_eq!(indices, vec![1, 2, 3]);
    }
}
