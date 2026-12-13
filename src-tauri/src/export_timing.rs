//! Exclusive wall time on the synchronous export worker. Place scopes around
//! joined parallel work, never inside Rayon tasks. GPU scopes include waits.
use serde::Serialize;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    marker::PhantomData,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Stage {
    Other,
    SourceOpen,
    RawRead,
    Bayer,
    BayerDenoise,
    Color,
    RgbDenoise,
    Chroma,
    Luma,
    Detail,
    GpuPrepare,
    GpuRender,
    OutputWait,
    Output,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Profile {
    pub iso: Option<u32>,
    pub sensor_version: Option<u32>,
    pub neural_backend: Option<&'static str>,
    pub cache_hit: bool,
    pub metal_chroma_strips: u32,
    pub metal_luma_strips: u32,
    pub metal_detail_strips: u32,
    pub rgb_fallback: bool,
    pub overlap_us: u64,
    pub bayer_gpu_wait_us: u64,
    pub render_gpu_wait_us: u64,
    pub released_input_bytes: u64,
    pub gpu_processor_built: bool,
    pub stages_us: BTreeMap<Stage, u64>,
}

struct Clock {
    active: Stage,
    since: Instant,
    times: BTreeMap<Stage, Duration>,
    profile: Profile,
}

impl Clock {
    fn switch(&mut self, next: Stage, now: Instant) -> Stage {
        *self.times.entry(self.active).or_default() += now - self.since;
        self.since = now;
        std::mem::replace(&mut self.active, next)
    }
}

thread_local! {
    static CLOCK: RefCell<Option<Clock>> = const { RefCell::new(None) };
}

// Both guards must stay on the calling thread, including during unwind.
pub(crate) struct Session(Option<Clock>, PhantomData<Rc<()>>);

impl Session {
    pub fn start(now: Instant) -> Self {
        Self(
            CLOCK.replace(Some(Clock {
                active: Stage::Other,
                since: now,
                times: Default::default(),
                profile: Profile::default(),
            })),
            PhantomData,
        )
    }

    pub fn finish(self, now: Instant) -> Profile {
        let mut clock = CLOCK.take().unwrap();
        clock.switch(Stage::Other, now);
        clock.profile.stages_us = clock
            .times
            .into_iter()
            .map(|(stage, time)| (stage, time.as_micros() as u64))
            .collect();
        clock.profile
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        CLOCK.set(self.0.take());
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn active() -> bool {
    CLOCK.with_borrow(Option::is_some)
}

// The two Metal queues have independent devices. Alternate at the boundaries
// of a submitted Bayer strip and the final render + readback of one tile.
// Never hold this gate while scheduling CPU/Rayon work or encoding rows.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn gpu_slot(bayer: bool) -> Option<std::sync::MutexGuard<'static, ()>> {
    static SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if !active() {
        return None;
    }
    let start = Instant::now();
    let slot = SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let waited = start.elapsed().as_micros() as u64;
    annotate(|p| {
        if bayer {
            p.bayer_gpu_wait_us += waited
        } else {
            p.render_gpu_wait_us += waited
        }
    });
    Some(slot)
}

pub(crate) fn annotate(f: impl FnOnce(&mut Profile)) {
    CLOCK.with_borrow_mut(|slot| {
        if let Some(clock) = slot {
            f(&mut clock.profile);
        }
    });
}

#[must_use]
pub(crate) struct Scope(Option<Stage>, PhantomData<Rc<()>>);

impl Stage {
    pub fn enter(self) -> Scope {
        Scope(
            CLOCK.with_borrow_mut(|slot| slot.as_mut().map(|c| c.switch(self, Instant::now()))),
            PhantomData,
        )
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(previous) = self.0 {
            CLOCK.with_borrow_mut(|slot| {
                if let Some(clock) = slot {
                    clock.switch(previous, Instant::now());
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_encoding_is_exclusive_and_accumulates() {
        let t = Instant::now();
        let mut clock = Clock {
            active: Stage::GpuRender,
            since: t,
            times: Default::default(),
            profile: Profile::default(),
        };
        for (us, next) in [
            (3, Stage::Output),
            (7, Stage::GpuRender),
            (8, Stage::Output),
            (10, Stage::Other),
        ] {
            clock.switch(next, t + Duration::from_micros(us));
        }
        assert_eq!(clock.times[&Stage::GpuRender].as_micros(), 4);
        assert_eq!(clock.times[&Stage::Output].as_micros(), 6);
    }

    #[test]
    fn sessions_isolate_workers_and_unwind() {
        let _ = std::panic::catch_unwind(|| {
            let _session = Session::start(Instant::now());
            let _stage = Stage::RawRead.enter();
            annotate(|p| p.iso = Some(6400));
            panic!("simulated decode failure");
        });
        assert!(CLOCK.take().is_none());
        let session = Session::start(Instant::now());
        {
            let _outer = Stage::Bayer.enter();
            std::thread::spawn(|| {
                annotate(|p| p.iso = Some(100));
                assert!(CLOCK.take().is_none());
            })
            .join()
            .unwrap();
            let _inner = Stage::BayerDenoise.enter();
        }
        let profile = session.finish(Instant::now());
        assert!(profile.iso.is_none());
        assert_eq!(profile.stages_us.len(), 3);
        assert!(profile.stages_us.contains_key(&Stage::BayerDenoise));
        assert!(CLOCK.take().is_none());
    }
}
