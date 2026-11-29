//! Per-asset preparation locks and private scratch directories.
use crate::media::JobControl;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock, Weak,
    },
    thread,
    time::Duration,
};

type Locks = Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>;
static LOCKS: OnceLock<Locks> = OnceLock::new();
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// Waiters can cancel independently. A cancelled/failed owner leaves the next caller free to retry.
pub fn prepare<T>(
    key: &Path,
    control: &JobControl,
    build: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let key = key
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.join(key.file_name().unwrap_or_default()))
        .unwrap_or_else(|| key.to_owned());
    let lock = {
        let mut locks = LOCKS.get_or_init(Default::default).lock().unwrap();
        locks.retain(|_, lock| lock.strong_count() > 0);
        let entry = locks.entry(key).or_default();
        match entry.upgrade() {
            Some(lock) => lock,
            None => {
                let lock = Arc::new(Mutex::new(()));
                *entry = Arc::downgrade(&lock);
                lock
            }
        }
    };
    loop {
        if control.is_cancelled() {
            return Err("Cancelled".into());
        }
        match lock.try_lock() {
            Ok(_guard) => {
                control.detail.lock().unwrap().clear();
                return build();
            }
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                let _guard = poisoned.into_inner();
                return build();
            }
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        *control.detail.lock().unwrap() = "Waiting for audio preparation…".into();
        thread::sleep(Duration::from_millis(20));
    }
}

pub struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new(parent: &Path, prefix: &str) -> Result<Self, String> {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        loop {
            let path = parent.join(format!(
                "{prefix}-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    #[test]
    fn waiters_share_preparation_and_cancellation_does_not_stop_the_owner() {
        let work = Scratch::new(&std::env::temp_dir(), "minicut-lock-test").unwrap();
        let key = work.0.join("audio");
        let other = key.clone();
        let (began_tx, began_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let owner = thread::spawn(move || {
            prepare(&other, &JobControl::default(), || {
                began_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                fs::write(&other, b"done").unwrap();
                Ok(())
            })
        });
        began_rx.recv().unwrap();
        let cancelled = JobControl::default();
        cancelled.cancel();
        assert_eq!(
            prepare(&key, &cancelled, || Ok(())).unwrap_err(),
            "Cancelled"
        );
        let next = key.clone();
        let waiter = thread::spawn(move || {
            prepare(&next, &JobControl::default(), || {
                assert_eq!(fs::read(&next).unwrap(), b"done");
                Ok(())
            })
        });
        release_tx.send(()).unwrap();
        owner.join().unwrap().unwrap();
        waiter.join().unwrap().unwrap();
    }
}
