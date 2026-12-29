//! Low-frequency snapshots of the actual Rayon conversion pool. The output
//! writer and discovery tasks are not counted as chunk-conversion workers.
use super::{ConversionOptions, Progress};
use crate::error::Result;
use std::{
    sync::{
        Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) struct TerrainWorkers {
    total: u32,
    chunks: u64,
    active: AtomicU32,
    done: AtomicU64,
    last_sample: Mutex<Option<Instant>>,
}
impl TerrainWorkers {
    pub(super) fn new(total: usize, chunks: u64) -> Self {
        Self {
            total: u32::try_from(total).unwrap_or(u32::MAX),
            chunks,
            active: AtomicU32::new(0),
            done: AtomicU64::new(0),
            last_sample: Mutex::new(None),
        }
    }
    pub(super) fn run<T>(
        &self,
        options: &ConversionOptions,
        convert: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        if options.progress.is_none() {
            return convert();
        }
        struct Active<'a>(&'a AtomicU32);
        impl Drop for Active<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        self.active.fetch_add(1, Ordering::Relaxed);
        let guard = Active(&self.active);
        let result = convert();
        drop(guard);
        if result.is_ok() {
            let done = self.done.fetch_add(1, Ordering::Relaxed) + 1;
            if (done == 1 || done % 16 == 0)
                && let Ok(mut last) = self.last_sample.try_lock()
                && last.is_none_or(|t| t.elapsed() >= Duration::from_millis(130))
            {
                // Read after claiming the sample. A descheduled earlier worker
                // cannot publish an older count after a newer one.
                options.report(self.progress(self.done.load(Ordering::Relaxed)));
                *last = Some(Instant::now());
            }
        }
        result
    }
    pub(super) fn progress(&self, done: u64) -> Progress {
        let mut p = Progress::new("terrain", done, Some(self.chunks));
        p.workers = Some((self.active.load(Ordering::Relaxed), self.total));
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    #[test]
    fn samples_overlap_and_returns_to_zero_after_error() {
        let w = TerrainWorkers::new(2, 2);
        let b = Barrier::new(2);
        let sampled = Barrier::new(2);
        let opt = ConversionOptions::default().with_progress(Arc::new(|_| {}));
        let job = || {
            w.run(&opt, || {
                b.wait();
                assert_eq!(w.progress(0).workers, Some((2, 2)));
                sampled.wait();
                Ok(())
            })
        };
        std::thread::scope(|s| {
            let other = s.spawn(job);
            job().unwrap();
            other.join().unwrap().unwrap();
        });
        assert_eq!(w.progress(2).workers, Some((0, 2)));
        let _: Result<()> = w.run(&opt, || Err(crate::error::WorldPortError::Cancelled));
        assert_eq!(w.progress(2).workers, Some((0, 2)));
        assert_eq!(w.done.load(Ordering::Relaxed), 2);
    }
}
