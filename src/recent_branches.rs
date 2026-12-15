use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

#[derive(Default, Serialize, Deserialize)]
pub struct Previous {
    pub branch: Option<String>,
}

impl Previous {
    pub fn load(project: &Path) -> io::Result<Self> {
        let path = crate::settings::PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("checkout.json");
        Self::read(&path, &crate::settings::project_key(project))
    }

    fn read(path: &Path, project_key: &str) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(64 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 64 * 1024 {
            return Err(io::Error::other(
                "The previous branch state exceeds its file limit.",
            ));
        }
        let (key, saved): (String, Self) = serde_json::from_slice(&bytes)?;
        if key != project_key
            || saved
                .branch
                .as_ref()
                .is_some_and(|name| name.len() > 4096 || !crate::push::valid_ref_name(name))
        {
            return Err(io::Error::other(
                "The previous branch state is invalid for this project.",
            ));
        }
        Ok(saved)
    }

    pub fn save(project: &Path, branch: &str) -> io::Result<()> {
        let path = crate::settings::PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("checkout.json");
        Self::write(&path, &crate::settings::project_key(project), branch)
    }

    fn write(path: &Path, key: &str, branch: &str) -> io::Result<()> {
        Self::read(path, key)?;
        if branch.len() > 4096 || !crate::push::valid_ref_name(branch) {
            return Err(io::Error::other("The previous branch name is invalid."));
        }
        crate::persistence::write_json_atomic(
            path,
            &(
                key,
                Self {
                    branch: Some(branch.to_owned()),
                },
            ),
            64 * 1024,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_branch_preserves_unicode_and_refuses_damaged_or_wrong_project_data() {
        let path = std::env::temp_dir().join(format!(
            "rustgit-previous-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(Previous::read(&path, "one").unwrap().branch.is_none());
        Previous::write(&path, "one", "feature/ї").unwrap();
        assert_eq!(
            Previous::read(&path, "one").unwrap().branch.as_deref(),
            Some("feature/ї")
        );
        let original = fs::read(&path).unwrap();
        assert!(Previous::write(&path, "two", "main").is_err());
        assert!(Previous::write(&path, "one", "bad..name").is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::write(&path, b"damaged").unwrap();
        assert!(Previous::write(&path, "one", "main").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"damaged");
        fs::write(&path, vec![b' '; 64 * 1024 + 1]).unwrap();
        assert!(Previous::read(&path, "one").is_err());
        fs::remove_file(path).unwrap();
    }
}
