use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read},
    path::PathBuf,
};

const LIMIT: usize = 4096;
pub const MAX_TAB_LIMIT: u8 = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Placement {
    #[default]
    Top,
    Bottom,
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloseButton {
    Left,
    #[default]
    Right,
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AfterClose {
    #[default]
    Left,
    Right,
    Recent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Overflow {
    #[default]
    Unused,
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    version: u8,
    pub placement: Placement,
    pub close_button: CloseButton,
    pub icons: bool,
    pub extensions: bool,
    pub tooltips: bool,
    pub mark_modified: bool,
    pub show_directory: bool,
    pub pinned_row: bool,
    pub after_close: AfterClose,
    pub tab_limit: u8,
    pub overflow: Overflow,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            placement: Placement::Top,
            close_button: CloseButton::Right,
            icons: true,
            extensions: true,
            tooltips: true,
            mark_modified: true,
            show_directory: true,
            pinned_row: false,
            after_close: AfterClose::Left,
            tab_limit: 30,
            overflow: Overflow::Unused,
        }
    }
}

impl Preferences {
    fn path() -> io::Result<PathBuf> {
        crate::settings::data_root()
            .map(|root| root.join("editor-tabs.json"))
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))
    }

    pub fn read() -> io::Result<Self> {
        let file = match File::open(Self::path()?) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(io::Error::other(
                "The editor tab settings file is too large.",
            ));
        }
        let preferences: Self = serde_json::from_slice(&bytes)?;
        if preferences.version != 1 {
            return Err(io::Error::other(
                "The editor tab settings version is unsupported.",
            ));
        }
        Ok(Self {
            tab_limit: preferences.tab_limit.clamp(1, MAX_TAB_LIMIT),
            ..preferences
        })
    }

    pub fn save(self) -> io::Result<()> {
        Self::read()?;
        crate::persistence::write_json_atomic(&Self::path()?, &self, LIMIT)
    }
}
