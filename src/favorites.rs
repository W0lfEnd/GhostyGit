use crate::{
    navigation::Branch,
    settings::{PushPreferences, project_key},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::Path,
};

const FILE_LIMIT: usize = 128 * 1024;
const ENTRY_LIMIT: usize = 1024;

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Favorites {
    overrides: BTreeMap<String, bool>,
}

fn predefined(reference: &str) -> bool {
    matches!(
        reference,
        "refs/heads/main"
            | "refs/heads/master"
            | "refs/remotes/origin/main"
            | "refs/remotes/origin/master"
    )
}

fn valid(reference: &str) -> bool {
    reference.len() <= 4096
        && reference
            .strip_prefix("refs/heads/")
            .or_else(|| reference.strip_prefix("refs/remotes/"))
            .or_else(|| reference.strip_prefix("refs/tags/"))
            .is_some_and(crate::push::valid_ref_name)
}

impl Favorites {
    pub fn contains(&self, branch: &Branch) -> bool {
        self.overrides
            .get(&branch.reference)
            .copied()
            .unwrap_or_else(|| predefined(&branch.reference))
    }

    pub fn toggle(&mut self, branch: &Branch) -> io::Result<bool> {
        let selected = !self.contains(branch);
        self.set(&branch.reference, selected)?;
        Ok(selected)
    }

    fn set(&mut self, reference: &str, favorite: bool) -> io::Result<()> {
        if !valid(reference) {
            return Err(io::Error::other(
                "The favorite branch reference is invalid.",
            ));
        }
        if favorite == predefined(reference) {
            self.overrides.remove(reference);
        } else {
            if !self.overrides.contains_key(reference) && self.overrides.len() >= ENTRY_LIMIT {
                return Err(io::Error::other("The favorite branch limit is reached."));
            }
            self.overrides.insert(reference.to_owned(), favorite);
        }
        Ok(())
    }

    pub fn load(project: &Path) -> io::Result<Self> {
        let path = PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("favorites.json");
        Self::read(&path, &project_key(project))
    }

    fn read(path: &Path, key: &str) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take((FILE_LIMIT + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > FILE_LIMIT {
            return Err(io::Error::other(
                "The favorite branches exceed their file limit.",
            ));
        }
        let (project, saved): (String, Self) = serde_json::from_slice(&bytes)?;
        if project != key
            || saved.overrides.len() > ENTRY_LIMIT
            || saved.overrides.keys().any(|reference| !valid(reference))
        {
            return Err(io::Error::other(
                "The favorite branches are invalid for this project.",
            ));
        }
        Ok(saved)
    }

    pub fn save_choice(project: &Path, reference: &str, favorite: bool) -> io::Result<Self> {
        let path = PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("favorites.json");
        let key = project_key(project);
        let mut saved = Self::read(&path, &key)?;
        saved.set(reference, favorite)?;
        saved.write(&path, &key)?;
        Ok(saved)
    }

    fn write(&self, path: &Path, key: &str) -> io::Result<()> {
        crate::persistence::write_json_atomic(path, &(key, self), FILE_LIMIT)
    }
}

impl crate::persistence::Stored for Favorites {
    fn save(&self, project: &Path) -> io::Result<()> {
        Self::load(project)?;
        let path = PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("favorites.json");
        self.write(&path, &project_key(project))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn branch(reference: &str) -> Branch {
        Branch {
            reference: reference.into(),
            name: String::new(),
            id: String::new(),
            current: false,
            local: reference.starts_with("refs/heads/"),
            tag: reference.starts_with("refs/tags/"),
            upstream: String::new(),
            ahead: 0,
            behind: 0,
        }
    }

    #[test]
    fn defaults_and_exclusions_keep_local_and_remote_names_distinct() {
        let mut saved = Favorites::default();
        let main = branch("refs/heads/main");
        assert!(saved.contains(&main));
        assert!(!saved.toggle(&main).unwrap());
        assert!(!saved.contains(&main));
        assert!(saved.contains(&branch("refs/remotes/origin/main")));
        assert!(!saved.contains(&branch("refs/heads/origin/main")));
        assert!(saved.toggle(&main).unwrap());
        assert!(saved.overrides.is_empty());
        assert!(saved.toggle(&branch("refs/heads/feature/ї")).unwrap());
        let tag = branch("refs/tags/main");
        assert!(!saved.contains(&tag));
        assert!(saved.toggle(&tag).unwrap());
        assert!(!saved.toggle(&main).unwrap());
        assert!(saved.contains(&tag));
        assert!(saved.contains(&branch("refs/remotes/origin/main")));
    }

    #[test]
    fn atomic_preferences_preserve_unicode_and_reject_corrupt_or_oversized_data() {
        let path = std::env::temp_dir().join(format!(
            "rustgit-favorites-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let branch = branch("refs/heads/feature/ї");
        let mut saved = Favorites::default();
        saved.toggle(&branch).unwrap();
        saved.write(&path, "one").unwrap();
        assert!(Favorites::read(&path, "one").unwrap().contains(&branch));
        assert!(Favorites::read(&path, "two").is_err());
        let original = fs::read(&path).unwrap();
        assert!(!original.is_empty());
        fs::write(&path, b"bad").unwrap();
        assert!(Favorites::read(&path, "one").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"bad");
        fs::write(&path, vec![b' '; FILE_LIMIT + 1]).unwrap();
        assert!(Favorites::read(&path, "one").is_err());
        fs::remove_file(path).unwrap();
        assert!(saved.set("refs/notes/a", true).is_err());
        for index in 1..ENTRY_LIMIT {
            saved.set(&format!("refs/heads/{index}"), true).unwrap();
        }
        assert!(saved.set("refs/heads/overflow", true).is_err());
        saved.set(&branch.reference, false).unwrap();
        saved.set("refs/heads/overflow", true).unwrap();
    }
}
