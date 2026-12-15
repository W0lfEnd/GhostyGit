use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    path::Path,
};

const LIMIT: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expansion {
    pub local: bool,
    pub remote: bool,
    #[serde(default = "recent_default")]
    pub recent: bool,
    #[serde(default)]
    pub tags: bool,
    pub folders: BTreeSet<String>,
}

impl Default for Expansion {
    fn default() -> Self {
        Self {
            local: true,
            remote: false,
            recent: true,
            tags: false,
            folders: BTreeSet::new(),
        }
    }
}

fn recent_default() -> bool {
    true
}

fn top_level(reference: &str) -> bool {
    let reference = reference.strip_prefix("recent:").unwrap_or(reference);
    reference
        .strip_prefix("refs/heads/")
        .or_else(|| reference.strip_prefix("refs/remotes/"))
        .or_else(|| reference.strip_prefix("refs/tags/"))
        .is_some_and(|name| !name.contains('/') && crate::push::valid_ref_name(name))
}

impl Expansion {
    pub fn matches(
        &self,
        local: bool,
        remote: bool,
        recent: bool,
        tags: bool,
        expanded: &BTreeSet<String>,
    ) -> bool {
        if self.local != local
            || self.remote != remote
            || self.recent != recent
            || self.tags != tags
        {
            return false;
        }
        let mut count = 0;
        for reference in expanded.iter().filter(|reference| {
            top_level(reference)
                && if reference.starts_with("recent:") {
                    recent
                } else if reference.starts_with("refs/heads/") {
                    local
                } else if reference.starts_with("refs/tags/") {
                    tags
                } else {
                    remote
                }
        }) {
            if !self.folders.contains(reference) {
                return false;
            }
            count += 1;
        }
        count == self.folders.len()
    }

    pub fn capture(
        local: bool,
        remote: bool,
        recent: bool,
        tags: bool,
        expanded: &BTreeSet<String>,
    ) -> Self {
        Self {
            local,
            remote,
            recent,
            tags,
            folders: expanded
                .iter()
                .filter(|reference| {
                    top_level(reference)
                        && if reference.starts_with("recent:") {
                            recent
                        } else if reference.starts_with("refs/heads/") {
                            local
                        } else if reference.starts_with("refs/tags/") {
                            tags
                        } else {
                            remote
                        }
                })
                .cloned()
                .collect(),
        }
    }

    pub fn load(project: &Path) -> io::Result<Self> {
        let path = crate::settings::PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("branch-tree.json");
        Self::read(&path, &crate::settings::project_key(project))
    }

    fn read(path: &Path, key: &str) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(io::Error::other(
                "The branch tree state exceeds its file limit.",
            ));
        }
        let (project, saved): (String, Self) = serde_json::from_slice(&bytes)?;
        if project != key
            || saved.folders.len() > 4096
            || saved.folders.iter().map(String::len).sum::<usize>() > 512 * 1024
            || saved.folders.iter().any(|reference| !top_level(reference))
        {
            return Err(io::Error::other(
                "The branch tree state is invalid for this project.",
            ));
        }
        Ok(saved)
    }
}

impl crate::persistence::Stored for Expansion {
    fn save(&self, project: &Path) -> io::Result<()> {
        Self::load(project)?;
        let path = crate::settings::PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("branch-tree.json");
        crate::persistence::write_json_atomic(
            &path,
            &(crate::settings::project_key(project), self),
            LIMIT,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_local_and_tag_prefixes_keep_separate_expansion_state() {
        let expanded = BTreeSet::from([
            "recent:refs/heads/release".into(),
            "refs/heads/release".into(),
            "refs/tags/release".into(),
            "refs/tags/release/nested".into(),
        ]);
        let saved = Expansion::capture(false, false, true, true, &expanded);
        assert_eq!(
            saved.folders,
            BTreeSet::from([
                "recent:refs/heads/release".into(),
                "refs/tags/release".into()
            ])
        );
        assert!(saved.matches(false, false, true, true, &expanded));
        assert!(!saved.matches(false, false, true, false, &expanded));
        let old: Expansion =
            serde_json::from_str(r#"{"local":true,"remote":false,"folders":[]}"#).unwrap();
        assert!(old.recent && !old.tags);
    }

    #[test]
    fn saved_paths_include_only_expanded_top_levels_and_keep_namespaces_distinct() {
        let expanded = BTreeSet::from([
            "refs/heads/feature".into(),
            "refs/heads/feature/nested".into(),
            "refs/remotes/feature".into(),
            "refs/remotes/origin".into(),
        ]);
        let both = Expansion::capture(true, true, true, false, &expanded);
        assert_eq!(both.folders.len(), 3);
        let local = Expansion::capture(true, false, true, false, &expanded);
        assert!(both.matches(true, true, true, false, &expanded));
        assert!(local.matches(true, false, true, false, &expanded));
        assert!(!local.matches(true, true, true, false, &expanded));
        assert_eq!(local.folders, BTreeSet::from(["refs/heads/feature".into()]));
        assert!(
            Expansion::capture(false, false, false, false, &expanded)
                .folders
                .is_empty()
        );
    }

    #[test]
    fn tree_state_round_trip_preserves_unicode_and_rejects_invalid_data() {
        let path = std::env::temp_dir().join(format!(
            "rustgit-tree-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let saved = Expansion {
            local: true,
            remote: true,
            folders: BTreeSet::from(["refs/heads/фіча".into(), "refs/remotes/origin".into()]),
            ..Expansion::default()
        };
        crate::persistence::write_json_atomic(&path, &("one", &saved), LIMIT).unwrap();
        assert_eq!(Expansion::read(&path, "one").unwrap(), saved);
        assert!(Expansion::read(&path, "two").is_err());
        fs::write(&path, b"bad").unwrap();
        assert!(Expansion::read(&path, "one").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"bad");
        fs::write(&path, vec![b' '; LIMIT + 1]).unwrap();
        assert!(Expansion::read(&path, "one").is_err());
        fs::remove_file(path).unwrap();
    }
}
