use crate::push::{Target, UpdateMethod};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 128 * 1024;
const TARGET_LIMIT: usize = 512;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct PushPreferences {
    #[serde(default)]
    silent_targets: Vec<Target>,
    #[serde(default)]
    pub update_method: Option<UpdateMethod>,
    #[serde(default)]
    pub auto_update: bool,
    #[serde(default)]
    pub skip_update_dialog: bool,
}

impl PushPreferences {
    pub fn silent(&self, target: &Target) -> bool {
        self.silent_targets.contains(target)
    }

    pub fn force_allowed(target: &Target) -> bool {
        Self::branch_force_allowed(&target.branch)
    }

    pub(crate) fn branch_force_allowed(branch: &str) -> bool {
        !matches!(
            branch.strip_prefix("refs/heads/").unwrap_or(branch),
            "main" | "master"
        )
    }

    pub fn load(project: &Path) -> Self {
        Self::location(project)
            .and_then(|path| Self::read(&path, &project_key(project)).ok())
            .unwrap_or_default()
    }

    pub fn remember(project: &Path, target: &Target) -> io::Result<()> {
        let path = Self::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?;
        let key = project_key(project);
        let mut preferences = Self::read(&path, &key).unwrap_or_default();
        if !preferences.silent(target) {
            if preferences.silent_targets.len() >= TARGET_LIMIT {
                preferences.silent_targets.remove(0);
            }
            preferences.silent_targets.push(target.clone());
        }
        preferences.write(&path, key)
    }

    pub fn save_update(project: &Path, method: UpdateMethod, automatic: bool) -> io::Result<()> {
        let path = Self::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?;
        let key = project_key(project);
        let mut preferences = Self::read(&path, &key).unwrap_or_default();
        preferences.update_method = Some(method);
        preferences.auto_update = automatic;
        preferences.write(&path, key)
    }

    pub fn save_project_update(project: &Path, method: UpdateMethod, skip: bool) -> io::Result<()> {
        let path = Self::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?;
        let key = project_key(project);
        let mut preferences = Self::read(&path, &key).unwrap_or_default();
        if preferences.update_method == Some(method) && preferences.skip_update_dialog == skip {
            return Ok(());
        }
        preferences.update_method = Some(method);
        preferences.skip_update_dialog = skip;
        preferences.write(&path, key)
    }

    pub(crate) fn location(project: &Path) -> Option<PathBuf> {
        let root = data_root()?;
        let hash = project_key(project)
            .bytes()
            .fold(0xcbf29ce484222325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        Some(root.join("projects").join(format!("{hash:016x}.json")))
    }

    fn read(path: &Path, key: &str) -> io::Result<Self> {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(io::Error::other(
                "The Push preferences exceed their size limit.",
            ));
        }
        let saved: ProjectPreferences = serde_json::from_slice(&bytes)?;
        if saved.project != key || saved.push.silent_targets.len() > TARGET_LIMIT {
            return Err(io::Error::other(
                "The Push preferences do not match this project.",
            ));
        }
        Ok(saved.push)
    }

    fn write(self, path: &Path, project: String) -> io::Result<()> {
        let bytes = serde_json::to_vec(&ProjectPreferences {
            project,
            push: self,
        })?;
        if bytes.len() > LIMIT {
            return Err(io::Error::other(
                "The Push preferences exceed their size limit.",
            ));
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
            drop(file);
            fs::rename(&temporary, path)
        })();
        let _ = fs::remove_file(temporary);
        result
    }
}

pub(crate) fn data_root() -> Option<PathBuf> {
    std::env::var_os("RUSTGIT_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            #[cfg(windows)]
            {
                std::env::var_os("APPDATA")
                    .map(PathBuf::from)
                    .map(|path| branded_data_root(&path, "GhostyGit", "RustGit"))
            }
            #[cfg(not(windows))]
            {
                std::env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .or_else(|| {
                        std::env::var_os("HOME").map(|path| PathBuf::from(path).join(".config"))
                    })
                    .map(|path| branded_data_root(&path, "ghostygit", "rustgit"))
            }
        })
}

fn branded_data_root(base: &Path, current: &str, legacy: &str) -> PathBuf {
    let current = base.join(current);
    let legacy = base.join(legacy);
    if !current.is_dir() && legacy.is_dir() {
        legacy
    } else {
        current
    }
}

#[derive(Serialize, Deserialize)]
struct ProjectPreferences {
    project: String,
    push: PushPreferences,
}

pub(crate) fn project_key(project: &Path) -> String {
    let path = fs::canonicalize(project).unwrap_or_else(|_| project.to_owned());
    let key = path.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        key.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_force_targets_match_only_the_project_remote_and_branch() {
        let path = std::env::temp_dir().join(format!(
            "rustgit-preferences-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let target = Target {
            remote: "origin".into(),
            branch: "feature/українська".into(),
        };
        let mut saved = PushPreferences {
            silent_targets: vec![target.clone()],
            ..Default::default()
        };
        saved.clone().write(&path, "project-a".into()).unwrap();
        saved.silent_targets.push(Target {
            remote: "backup".into(),
            branch: "other".into(),
        });
        saved.update_method = Some(UpdateMethod::Rebase);
        saved.auto_update = true;
        saved.write(&path, "project-a".into()).unwrap();
        let loaded = PushPreferences::read(&path, "project-a").unwrap();
        assert_eq!(loaded.update_method, Some(UpdateMethod::Rebase));
        assert!(loaded.auto_update);
        assert!(loaded.silent(&target));
        assert!(!loaded.silent(&Target {
            remote: "backup".into(),
            ..target.clone()
        }));
        assert!(!loaded.silent(&Target {
            branch: "different".into(),
            ..target
        }));
        assert!(PushPreferences::read(&path, "project-b").is_err());
        fs::write(&path, vec![b' '; LIMIT + 1]).unwrap();
        assert!(PushPreferences::read(&path, "project-a").is_err());
        fs::remove_file(path).unwrap();
    }
}
