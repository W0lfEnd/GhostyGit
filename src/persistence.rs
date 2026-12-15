use serde::Serialize;
use std::{
    fs,
    io::{self, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

pub trait Stored: Send + Sync + 'static {
    fn save(&self, project: &Path) -> io::Result<()>;
}

struct Saved<T> {
    value: Arc<T>,
    revision: u64,
}

pub struct Pending<T> {
    revision: AtomicU64,
    saved: Mutex<Saved<T>>,
}

impl<T: Stored> Pending<T> {
    pub fn new(value: Arc<T>) -> Self {
        Self {
            revision: AtomicU64::new(0),
            saved: Mutex::new(Saved { value, revision: 0 }),
        }
    }

    pub fn advance(&self) -> u64 {
        self.revision.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn is_current(&self, revision: u64) -> bool {
        self.revision.load(Ordering::Acquire) == revision
    }

    pub fn save_if_current(
        &self,
        project: &Path,
        value: Arc<T>,
        revision: u64,
    ) -> io::Result<bool> {
        let mut saved = self
            .saved
            .lock()
            .map_err(|_| io::Error::other("The preferences writer is unavailable."))?;
        if !self.is_current(revision) {
            return Ok(false);
        }
        if saved.revision == revision && Arc::ptr_eq(&saved.value, &value) {
            return Ok(true);
        }
        if !Arc::ptr_eq(&saved.value, &value) {
            value.save(project)?;
        }
        *saved = Saved { value, revision };
        Ok(true)
    }

    pub fn flush(&self, project: &Path, value: Arc<T>) -> io::Result<()> {
        let revision = self.advance();
        self.save_if_current(project, value, revision).map(|_| ())
    }

    pub fn rollback(&self, revision: u64) -> io::Result<Option<Arc<T>>> {
        let mut saved = self
            .saved
            .lock()
            .map_err(|_| io::Error::other("The preferences writer is unavailable."))?;
        if !self.is_current(revision) {
            return Ok(None);
        }
        saved.revision = self.advance();
        Ok(Some(saved.value.clone()))
    }
}

pub fn write_json_atomic(path: &Path, value: &impl Serialize, limit: usize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > limit {
        return Err(io::Error::other("The preferences exceed their file limit."));
    }
    fs::create_dir_all(
        path.parent()
            .ok_or_else(|| io::Error::other("The preferences directory is unavailable."))?,
    )?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = path.with_extension(format!("{}-{nonce}.tmp", std::process::id()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    let _ = fs::remove_file(temporary);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Barrier, thread};

    struct Value {
        text: &'static str,
        writing: Option<Arc<Barrier>>,
        release: Option<Arc<Barrier>>,
    }
    impl Stored for Value {
        fn save(&self, path: &Path) -> io::Result<()> {
            if self.text == "error" {
                return Err(io::Error::other("The test write failed."));
            }
            if let Some(barrier) = &self.writing {
                barrier.wait();
            }
            if let Some(barrier) = &self.release {
                barrier.wait();
            }
            fs::write(path, self.text)
        }
    }
    fn value(text: &'static str) -> Arc<Value> {
        Arc::new(Value {
            text,
            writing: None,
            release: None,
        })
    }
    fn path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "rustgit-persistence-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn a_queued_older_write_cannot_replace_the_final_close() {
        let path = path();
        let pending = Arc::new(Pending::new(value("initial")));
        let revision = pending.advance();
        pending.flush(&path, value("final")).unwrap();
        assert!(
            !pending
                .save_if_current(&path, value("old"), revision)
                .unwrap()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "final");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_write_in_progress_finishes_before_the_final_close_write() {
        let path = path();
        let pending = Arc::new(Pending::new(value("initial")));
        let writing = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let old = Arc::new(Value {
            text: "old",
            writing: Some(writing.clone()),
            release: Some(release.clone()),
        });
        let revision = pending.advance();
        let task = {
            let pending = pending.clone();
            let path = path.clone();
            thread::spawn(move || pending.save_if_current(&path, old, revision).unwrap())
        };
        writing.wait();
        pending.advance();
        release.wait();
        pending.flush(&path, value("final")).unwrap();
        task.join().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "final");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn rollback_uses_the_last_written_value_without_a_ui_completion_callback() {
        let path = path();
        let pending = Pending::new(value("initial"));
        pending
            .save_if_current(&path, value("saved"), pending.advance())
            .unwrap();
        let revision = pending.advance();
        assert!(
            pending
                .save_if_current(&path, value("error"), revision)
                .is_err()
        );
        assert_eq!(pending.rollback(revision).unwrap().unwrap().text, "saved");
        assert!(pending.rollback(revision).unwrap().is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), "saved");
        pending.flush(&path, value("retry")).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "retry");
        fs::remove_file(path).unwrap();
    }
}
