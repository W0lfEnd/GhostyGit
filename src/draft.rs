use crate::settings::{PushPreferences, project_key};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

pub const MESSAGE_LIMIT: usize = 256 * 1024;
const FILE_LIMIT: usize = 2 * 1024 * 1024;
static WRITER: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Saved {
    project: String,
    message: String,
}

pub fn load(project: &Path) -> io::Result<String> {
    let path = PushPreferences::location(project)
        .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
        .with_extension("commit.json");
    load_at(&path, &project_key(project))
}

fn load_at(path: &Path, key: &str) -> io::Result<String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > FILE_LIMIT {
        return Err(io::Error::other("The commit draft exceeds its file limit."));
    }
    let saved: Saved = serde_json::from_slice(&bytes)?;
    if saved.project != key || saved.message.len() > MESSAGE_LIMIT {
        return Err(io::Error::other(
            "The commit draft does not match this project or exceeds its message limit.",
        ));
    }
    Ok(saved.message)
}

pub fn save(project: &Path, message: &str) -> io::Result<()> {
    let _lock = WRITER
        .lock()
        .map_err(|_| io::Error::other("The commit draft writer is unavailable."))?;
    save_project(project, message)
}

pub fn save_if_current(
    project: &Path,
    message: &str,
    revision: u64,
    current: &AtomicU64,
) -> io::Result<()> {
    let path = PushPreferences::location(project)
        .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
        .with_extension("commit.json");
    save_if_current_at(&path, project_key(project), message, revision, current)
}

fn save_if_current_at(
    path: &Path,
    key: String,
    message: &str,
    revision: u64,
    current: &AtomicU64,
) -> io::Result<()> {
    let _lock = WRITER
        .lock()
        .map_err(|_| io::Error::other("The commit draft writer is unavailable."))?;
    if current.load(Ordering::Acquire) == revision {
        save_at(path, key, message)?;
    }
    Ok(())
}

fn save_project(project: &Path, message: &str) -> io::Result<()> {
    let path = PushPreferences::location(project)
        .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
        .with_extension("commit.json");
    save_at(&path, project_key(project), message)
}

fn save_at(path: &Path, project: String, message: &str) -> io::Result<()> {
    if message.len() > MESSAGE_LIMIT {
        return Err(io::Error::other(
            "The commit message exceeds its 256 KiB limit.",
        ));
    }
    #[derive(Serialize)]
    struct Saving<'a> {
        project: &'a str,
        message: &'a str,
    }
    let bytes = serde_json::to_vec(&Saving {
        project: &project,
        message,
    })?;
    if bytes.len() > FILE_LIMIT {
        return Err(io::Error::other("The commit draft exceeds its file limit."));
    }
    fs::create_dir_all(
        path.parent()
            .ok_or_else(|| io::Error::other("The commit draft directory is unavailable."))?,
    )?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = path.with_extension(format!("{}-{nonce}.tmp", std::process::id()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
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

    #[test]
    fn a_queued_autosave_cannot_replace_the_final_saved_message() {
        use std::sync::Arc;
        let root = std::env::temp_dir().join(format!(
            "rustgit-draft-queued-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("draft.json");
        let revision = Arc::new(AtomicU64::new(1));
        let writer = WRITER.lock().unwrap();
        let pending_path = path.clone();
        let pending_revision = revision.clone();
        let pending = std::thread::spawn(move || {
            save_if_current_at(
                &pending_path,
                "a".into(),
                "Older message",
                1,
                &pending_revision,
            )
            .unwrap()
        });
        revision.store(2, Ordering::Release);
        save_at(&path, "a".into(), "Final message").unwrap();
        drop(writer);
        pending.join().unwrap();
        assert_eq!(load_at(&path, "a").unwrap(), "Final message");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn independent_drafts_restore_unicode_empty_and_maximum_messages() {
        let root = std::env::temp_dir().join(format!(
            "rustgit-draft-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let a = root.join("a.json");
        let b = root.join("b.json");
        assert_eq!(load_at(&a, "a").unwrap(), "");
        save_at(&a, "a".into(), "Перша зміна\n\nДеталі 🦀\n").unwrap();
        save_at(&b, "b".into(), "Different repository").unwrap();
        assert_eq!(load_at(&a, "a").unwrap(), "Перша зміна\n\nДеталі 🦀\n");
        assert_eq!(load_at(&b, "b").unwrap(), "Different repository");
        let maximum = "\u{1}".repeat(MESSAGE_LIMIT);
        save_at(&a, "a".into(), &maximum).unwrap();
        assert_eq!(load_at(&a, "a").unwrap(), maximum);
        assert!(save_at(&a, "a".into(), &"x".repeat(MESSAGE_LIMIT + 1)).is_err());
        assert_eq!(load_at(&a, "a").unwrap(), maximum);
        save_at(&a, "a".into(), "").unwrap();
        assert_eq!(load_at(&a, "a").unwrap(), "");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn damaged_or_mismatched_drafts_are_reported_without_erasure() {
        let root = std::env::temp_dir().join(format!(
            "rustgit-draft-errors-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("draft.json");
        fs::write(&path, b"{broken").unwrap();
        assert!(load_at(&path, "a").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{broken");
        save_at(&path, "a".into(), "Keep me").unwrap();
        assert!(load_at(&path, "b").is_err());
        assert_eq!(load_at(&path, "a").unwrap(), "Keep me");
        fs::write(&path, vec![b'x'; FILE_LIMIT + 1]).unwrap();
        assert!(load_at(&path, "a").is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
