use crate::git::{GitError, Repository};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
};

pub const CHANGES: u8 = 1;
pub const HISTORY: u8 = 2;
pub const PREVIEW: u8 = 4;
pub const MARKDOWN_IMAGE_PATH_LIMIT: usize = 96;

#[derive(Default)]
pub struct DirectoryChanges {
    pub all: bool,
    pub paths: Vec<PathBuf>,
}

impl DirectoryChanges {
    pub fn merge(&mut self, changes: Self) {
        if self.all || changes.all {
            self.rescan();
        } else {
            for path in changes.paths {
                self.insert(&path);
            }
        }
    }

    fn insert(&mut self, path: &Path) {
        if !self.all
            && !self
                .paths
                .iter()
                .any(|other| crate::navigation::same_path(other, path))
        {
            if self.paths.len() == 64 {
                self.rescan();
            } else {
                self.paths.push(path.to_owned());
            }
        }
    }

    fn rescan(&mut self) {
        self.all = true;
        self.paths = Vec::new();
    }
}

/// Tracked worktree files share the watcher. Each path retains one pending bit.
#[derive(Clone)]
pub struct Files(Arc<Mutex<Vec<(PathBuf, bool)>>>, usize);
impl Default for Files {
    fn default() -> Self {
        Self::with_limit(32)
    }
}
impl Files {
    fn with_limit(limit: usize) -> Self {
        Self(Arc::default(), limit)
    }

    pub fn set(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let mut files = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let mut next: Vec<(PathBuf, bool)> = Vec::new();
        for path in paths.into_iter().take(self.1) {
            if !next
                .iter()
                .any(|(other, _)| crate::navigation::same_path(other, &path))
            {
                let pending = files
                    .iter()
                    .any(|(other, pending)| *pending && crate::navigation::same_path(other, &path));
                next.push((path, pending));
            }
        }
        *files = next;
    }

    fn mark(&self, paths: Option<&[PathBuf]>) {
        let mut files = self.0.lock().unwrap_or_else(|error| error.into_inner());
        for (file, pending) in files.iter_mut() {
            *pending |= paths.is_none_or(|paths| paths.iter().any(|path| related(path, file)));
        }
    }

    pub fn take(&self) -> Vec<PathBuf> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter_mut()
            .filter_map(|(path, pending)| {
                if std::mem::take(pending) {
                    Some(path.clone())
                } else {
                    None
                }
            })
            .collect()
    }
}

/// One selected working path shares the existing watcher and event pulse.
#[derive(Clone, Default)]
pub struct Target(Arc<Mutex<Option<PathBuf>>>);

impl Target {
    pub fn set(&self, path: Option<PathBuf>) {
        *self.0.lock().unwrap_or_else(|error| error.into_inner()) = path;
    }

    fn affected(&self, paths: Option<&[PathBuf]>) -> bool {
        let selected = self.0.lock().unwrap_or_else(|error| error.into_inner());
        selected.as_ref().is_some_and(|selected| {
            paths.is_none_or(|paths| paths.iter().any(|path| related(path, selected)))
        })
    }
}

fn related(left: &Path, right: &Path) -> bool {
    left.starts_with(right)
        || right.starts_with(left)
        || left
            .ancestors()
            .any(|path| crate::navigation::same_path(path, right))
        || right
            .ancestors()
            .any(|path| crate::navigation::same_path(path, left))
}

/// The callback retains one pulse and three bits, regardless of the event count.
pub struct Monitor {
    _watcher: RecommendedWatcher,
}

pub struct Listener {
    receiver: async_channel::Receiver<()>,
    pending: Arc<AtomicU8>,
    target: Target,
    files: Files,
    markdown_images: Files,
    directories: Arc<Mutex<DirectoryChanges>>,
}

impl Listener {
    pub fn files(&self) -> Files {
        self.files.clone()
    }
    pub fn target(&self) -> Target {
        self.target.clone()
    }
    pub fn markdown_images(&self) -> Files {
        self.markdown_images.clone()
    }

    pub async fn recv(&self) -> Result<(), async_channel::RecvError> {
        self.receiver.recv().await
    }

    pub fn take(&self) -> u8 {
        while self.receiver.try_recv().is_ok() {}
        self.pending.swap(0, Ordering::AcqRel)
    }

    pub fn take_directories(&self) -> DirectoryChanges {
        std::mem::take(
            &mut *self
                .directories
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        )
    }
}

impl Monitor {
    pub fn new(repo: &Repository) -> Result<(Self, Listener), GitError> {
        let metadata = repo.metadata_directories()?;
        let root = repo.root.clone();
        let paths = metadata.clone();
        let (sender, receiver) = async_channel::bounded(1);
        let pending = Arc::new(AtomicU8::new(0));
        let bits = pending.clone();
        let target = Target::default();
        let watched = target.clone();
        let files = Files::default();
        let watched_files = files.clone();
        let markdown_images = Files::with_limit(MARKDOWN_IMAGE_PATH_LIMIT);
        let watched_images = markdown_images.clone();
        let directories = Arc::new(Mutex::new(DirectoryChanges::default()));
        let changed_directories = directories.clone();
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                let flags = match result {
                    Ok(event) if matches!(event.kind, EventKind::Access(_)) => 0,
                    Ok(event) if event.need_rescan() || event.paths.is_empty() => {
                        changed_directories
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .rescan();
                        watched_files.mark(None);
                        watched_images.mark(None);
                        CHANGES | HISTORY | if watched.affected(None) { PREVIEW } else { 0 }
                    }
                    Ok(event) => {
                        let flags = event
                            .paths
                            .iter()
                            .fold(0, |flags, path| flags | classify(path, &root, &paths));
                        if flags != 0 {
                            watched_files.mark(Some(&event.paths));
                            watched_images.mark(Some(&event.paths));
                        }
                        if matches!(
                            event.kind,
                            EventKind::Create(_)
                                | EventKind::Remove(_)
                                | EventKind::Modify(ModifyKind::Name(_))
                                | EventKind::Any
                        ) {
                            let mut folders = changed_directories
                                .lock()
                                .unwrap_or_else(|error| error.into_inner());
                            for path in &event.paths {
                                if paths.iter().any(|metadata| path.starts_with(metadata)) {
                                    continue;
                                }
                                if let Ok(relative) = path.strip_prefix(&root) {
                                    if let Some(parent) = relative.parent() {
                                        folders.insert(parent);
                                        // A collapsed folder can become expandable after its first child arrives.
                                        if let Some(ancestor) = parent.parent() {
                                            folders.insert(ancestor);
                                        }
                                    } else {
                                        folders.rescan();
                                    }
                                }
                            }
                        }
                        flags
                            | if flags != 0 && watched.affected(Some(&event.paths)) {
                                PREVIEW
                            } else {
                                0
                            }
                    }
                    Err(_) => {
                        changed_directories
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .rescan();
                        watched_files.mark(None);
                        watched_images.mark(None);
                        CHANGES | HISTORY | if watched.affected(None) { PREVIEW } else { 0 }
                    }
                };
                if flags != 0 {
                    bits.fetch_or(flags, Ordering::Release);
                    let _ = sender.try_send(());
                }
            })
            .map_err(|error| GitError(error.to_string()))?;
        watcher
            .watch(&repo.root, RecursiveMode::Recursive)
            .map_err(|error| GitError(error.to_string()))?;
        // Linked worktrees and submodules can keep metadata outside the worktree.
        for path in &metadata {
            if !path.starts_with(&repo.root)
                && !metadata
                    .iter()
                    .any(|parent| parent != path && path.starts_with(parent))
            {
                watcher
                    .watch(path, RecursiveMode::Recursive)
                    .map_err(|error| GitError(error.to_string()))?;
            }
        }
        Ok((
            Self { _watcher: watcher },
            Listener {
                receiver,
                pending,
                target,
                files,
                markdown_images,
                directories,
            },
        ))
    }
}

fn classify(path: &Path, root: &Path, metadata: &[PathBuf]) -> u8 {
    // Test the most specific Git directory first, including linked worktrees.
    if let Some(relative) = metadata
        .iter()
        .filter_map(|directory| path.strip_prefix(directory).ok())
        .min_by_key(|relative| relative.components().count())
    {
        let mut components = relative.components();
        let Some(first) = components.next() else {
            return CHANGES | HISTORY;
        };
        let first = first.as_os_str().to_string_lossy();
        if first == "index" {
            return CHANGES;
        }
        if first == "rustgit-saved-updates.json" {
            return CHANGES | HISTORY;
        }
        if matches!(
            first.as_ref(),
            "HEAD" | "refs" | "packed-refs" | "shallow" | "config"
        ) || first.ends_with("_HEAD")
            || first.starts_with("rebase-")
            || first == "sequencer"
        {
            if path
                .extension()
                .is_some_and(|extension| extension == "lock")
            {
                return 0;
            }
            return CHANGES | HISTORY;
        }
        return 0;
    }
    if path.starts_with(root) { CHANGES } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_files_coalesce_only_related_paths_and_keep_pending_bits() {
        let files = Files::default();
        files.set([
            PathBuf::from("project/src/one.rs"),
            PathBuf::from("project/two.rs"),
        ]);
        for _ in 0..1000 {
            files.mark(Some(&[PathBuf::from("project/src/one.rs")]));
        }
        files.mark(Some(&[PathBuf::from("project/unrelated.rs")]));
        assert_eq!(files.take(), [PathBuf::from("project/src/one.rs")]);
        assert!(files.take().is_empty());
        files.mark(Some(&[PathBuf::from("project/src")]));
        files.set([
            PathBuf::from("project/src/one.rs"),
            PathBuf::from("project/three.rs"),
        ]);
        assert_eq!(files.take(), [PathBuf::from("project/src/one.rs")]);
        files.mark(None);
        files.set([PathBuf::from("project/three.rs")]);
        assert_eq!(files.take(), [PathBuf::from("project/three.rs")]);
        files.set((0..100).map(|number| PathBuf::from(format!("project/{number}"))));
        files.mark(None);
        assert_eq!(files.take().len(), 32);
    }

    #[test]
    fn selected_preview_tracks_renames_directories_and_submodules_without_retaining_events() {
        let target = Target::default();
        assert!(!target.affected(None));
        target.set(Some(PathBuf::from("project/src/file.txt")));
        for path in ["project/src/file.txt", "project/src", "project"] {
            assert!(target.affected(Some(&[PathBuf::from(path)])), "{path}");
        }
        for path in [
            "project/.git/index",
            "project/src/other.txt",
            "other/file.txt",
        ] {
            assert!(!target.affected(Some(&[PathBuf::from(path)])), "{path}");
        }
        assert!(target.affected(None));
        #[cfg(windows)]
        assert!(target.affected(Some(&[PathBuf::from("PROJECT/SRC/FILE.TXT")])));
        target.set(Some(PathBuf::from("project/module")));
        assert!(target.affected(Some(&[PathBuf::from("project/module/.git")])));
        target.set(None);
        assert!(!target.affected(None));
        assert!(!target.affected(Some(&[PathBuf::from("project/module/.git")])));
    }

    #[test]
    fn metadata_events_ignore_objects_logs_and_locks() {
        let root = PathBuf::from("project");
        let metadata = vec![root.join(".git")];
        let event = |path: &str| classify(&root.join(path), &root, &metadata);
        assert_eq!(event("src/main.rs"), CHANGES);
        assert_eq!(event("new-directory"), CHANGES);
        assert_eq!(event(".git/index"), CHANGES);
        assert_eq!(event(".git/HEAD"), CHANGES | HISTORY);
        assert_eq!(event(".git/refs/heads/main"), CHANGES | HISTORY);
        for path in [
            ".git/index.lock",
            ".git/refs/heads/main.lock",
            ".git/objects/ab/123",
            ".git/logs/HEAD",
            ".git/COMMIT_EDITMSG",
        ] {
            assert_eq!(event(path), 0, "{path}");
        }
        assert_eq!(classify(Path::new("other/file"), &root, &metadata), 0);
    }

    #[test]
    fn linked_worktree_metadata_uses_the_specific_directory() {
        let root = PathBuf::from("worktree");
        let metadata = vec![
            PathBuf::from("main/.git"),
            PathBuf::from("main/.git/worktrees/worktree"),
        ];
        assert_eq!(
            classify(
                Path::new("main/.git/worktrees/worktree/HEAD"),
                &root,
                &metadata
            ),
            CHANGES | HISTORY
        );
        assert_eq!(
            classify(Path::new("main/.git/refs/heads/feature"), &root, &metadata),
            CHANGES | HISTORY
        );
    }
}
