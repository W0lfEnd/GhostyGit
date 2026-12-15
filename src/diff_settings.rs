use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Default,
    Blank,
}
impl Place {
    pub fn index(self) -> usize {
        match self {
            Self::Default => 0,
            Self::Blank => 1,
        }
    }
}

/// TextDiffSettingsHolder persists alignment and expansion defaults, but not sync.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    version: u8,
    pub aligned: bool,
    pub collapsed: [bool; 2],
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            aligned: false,
            collapsed: [false; 2],
        }
    }
}
impl Preferences {
    pub fn location() -> Option<PathBuf> {
        crate::settings::data_root().map(|root| root.join("diff-settings.json"))
    }
    pub fn read(path: &Path) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(io::Error::other(
                "The diff settings exceed their file limit.",
            ));
        }
        let settings: Self = serde_json::from_slice(&bytes)?;
        if settings.version != 1 {
            return Err(io::Error::other(
                "The diff settings version is unsupported.",
            ));
        }
        Ok(settings)
    }
}
impl crate::persistence::Stored for Preferences {
    fn save(&self, path: &Path) -> io::Result<()> {
        // Retain damaged or newer settings instead of overwriting them.
        Self::read(path)?;
        crate::persistence::write_json_atomic(path, self, LIMIT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::Stored;
    #[test]
    fn settings_preserve_shared_alignment_and_separate_expansion_without_sync() {
        let path = std::env::temp_dir().join(format!(
            "rustgit-diff-settings-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert_eq!(Preferences::read(&path).unwrap(), Preferences::default());
        let value = Preferences {
            aligned: true,
            collapsed: [true, false],
            ..Preferences::default()
        };
        value.save(&path).unwrap();
        assert_eq!(Preferences::read(&path).unwrap(), value);
        let json = fs::read_to_string(&path).unwrap();
        assert!(!json.contains("sync"));
        for bad in [
            "damaged".to_owned(),
            "{\"version\":2}".to_owned(),
            "{\"aligned\":7}".to_owned(),
            " ".repeat(LIMIT + 1),
        ] {
            fs::write(&path, &bad).unwrap();
            assert!(Preferences::read(&path).is_err());
            assert!(value.save(&path).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
        fs::remove_file(path).unwrap();
    }
}
