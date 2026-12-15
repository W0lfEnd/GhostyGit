use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Absolute,
    Name,
    ContentRoot,
    RepositoryRoot,
}

impl Format {
    pub const ALL: [Self; 4] = [
        Self::Absolute,
        Self::Name,
        Self::ContentRoot,
        Self::RepositoryRoot,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Absolute => "Absolute Path",
            Self::Name => "File Name",
            Self::ContentRoot => "Path from Content Root",
            Self::RepositoryRoot => "Path From Repository Root",
        }
    }
}

/// A single Git project uses its working tree as the content root.
/// Store the selection once. Build only the chosen clipboard value in full.
pub struct Paths {
    root: String,
    paths: Vec<File>,
}

struct File {
    path: PathBuf,
    repository_depth: usize,
}

impl Paths {
    pub fn new(root: &Path, paths: Vec<PathBuf>) -> Self {
        let mut seen = HashSet::new();
        let keep: Vec<_> = paths.iter().map(|path| seen.insert(path)).collect();
        drop(seen);
        let paths = paths
            .into_iter()
            .zip(keep)
            .filter_map(|(path, keep)| {
                keep.then_some(File {
                    path,
                    repository_depth: 0,
                })
            })
            .collect();
        Self {
            root: presentable_root(root),
            paths,
        }
    }
    pub fn prepare(root: &Path, paths: Vec<PathBuf>) -> io::Result<Self> {
        let mut result = Self::new(root, paths);
        let mut roots = HashMap::from([(PathBuf::new(), 0)]);
        let mut retained = Vec::with_capacity(result.paths.len());
        for mut file in result.paths {
            if crate::cancellation::Cancellation::current()
                .is_some_and(|token| token.is_cancelled())
            {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Copy preparation was cancelled.",
                ));
            }
            if file
                .path
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "The selected path is outside the project.",
                ));
            }
            let metadata = match fs::symlink_metadata(root.join(&file.path)) {
                Ok(metadata) => metadata,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            let directory = if metadata.is_dir() {
                file.path.as_path()
            } else {
                file.path.parent().unwrap_or(Path::new(""))
            };
            let mut visited = Vec::new();
            let mut depth = 0;
            for ancestor in directory.ancestors() {
                if let Some(cached) = roots.get(ancestor) {
                    depth = *cached;
                    break;
                }
                visited.push(ancestor.to_owned());
                match fs::symlink_metadata(root.join(ancestor).join(".git")) {
                    Ok(_) => {
                        depth = ancestor.components().count();
                        break;
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            for directory in visited {
                roots.insert(directory, depth);
            }
            file.repository_depth = depth;
            retained.push(file);
        }
        result.paths = retained;
        Ok(result)
    }
    pub fn len(&self) -> usize {
        self.paths.len()
    }
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
    pub fn available(&self, format: Format) -> bool {
        self.paths
            .iter()
            .any(|file| !self.value(format, file).trim().is_empty())
    }
    pub fn text(&self, format: Format) -> String {
        let mut text = String::new();
        for path in &self.paths {
            let value = self.value(format, path);
            if value.trim().is_empty() {
                continue;
            }
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&value);
        }
        text
    }
    pub fn preview(&self, format: Format, limit: usize) -> String {
        let mut text = String::new();
        let mut remaining = limit;
        for path in &self.paths {
            let value = self.value(format, path);
            if value.trim().is_empty() {
                continue;
            }
            let chars = (!text.is_empty())
                .then_some(' ')
                .into_iter()
                .chain(value.chars());
            for character in chars {
                if remaining == 0 {
                    text.push('…');
                    return text;
                }
                text.push(character);
                remaining -= 1;
            }
        }
        text
    }
    fn value<'a>(&'a self, format: Format, file: &'a File) -> Cow<'a, str> {
        let path = &file.path;
        if format == Format::Name {
            return if path.as_os_str().is_empty() {
                Path::new(&self.root).file_name()
            } else {
                path.file_name()
            }
            .unwrap_or_default()
            .to_string_lossy();
        }
        let relative_path = if format == Format::RepositoryRoot && file.repository_depth > 0 {
            Cow::Owned(
                path.components()
                    .skip(file.repository_depth)
                    .collect::<PathBuf>(),
            )
        } else {
            Cow::Borrowed(path.as_path())
        };
        let relative = relative_path.to_string_lossy().into_owned();
        if format != Format::Absolute {
            #[cfg(windows)]
            if relative.contains('\\') {
                return Cow::Owned(relative.replace('\\', "/"));
            }
            return Cow::Owned(relative);
        }
        let mut absolute = self.root.clone();
        if path.as_os_str().is_empty() {
            return Cow::Owned(absolute);
        }
        if !absolute.ends_with(std::path::MAIN_SEPARATOR) {
            absolute.push(std::path::MAIN_SEPARATOR);
        }
        #[cfg(windows)]
        absolute.push_str(&relative.replace('/', "\\"));
        #[cfg(not(windows))]
        absolute.push_str(&relative);
        Cow::Owned(absolute)
    }
}

fn presentable_root(root: &Path) -> String {
    let root = root.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(unc) = root.strip_prefix("\\\\?\\UNC\\") {
            return format!("\\\\{}", unc.replace('/', "\\"));
        }
        root.strip_prefix("\\\\?\\")
            .unwrap_or(&root)
            .replace('/', "\\")
    }
    #[cfg(not(windows))]
    root.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copying_preserves_selection_order_names_and_unicode_without_quoting_paths() {
        let root = std::env::temp_dir().join("Copy Project");
        let paths = Paths::new(
            &root,
            vec![
                "src/ї файл.rs".into(),
                "README.md".into(),
                "src/ї файл.rs".into(),
            ],
        );
        assert_eq!(paths.len(), 2);
        assert_eq!(paths.text(Format::Name), "ї файл.rs\nREADME.md");
        assert_eq!(paths.text(Format::ContentRoot), "src/ї файл.rs\nREADME.md");
        assert_eq!(
            paths.text(Format::RepositoryRoot),
            paths.text(Format::ContentRoot)
        );
        let absolute = paths.text(Format::Absolute);
        let lines: Vec<_> = absolute.lines().collect();
        assert_eq!(Path::new(lines[0]), root.join("src/ї файл.rs"));
        assert_eq!(Path::new(lines[1]), root.join("README.md"));
        assert!(!absolute.ends_with('\n'));
        assert_eq!(paths.preview(Format::Name, 3), "ї ф…");
        assert_eq!(paths.preview(Format::Name, 100), "ї файл.rs README.md");
    }
    #[cfg(windows)]
    #[test]
    fn absolute_paths_use_windows_separators_and_remove_device_prefixes_for_drives_and_unc() {
        for (root, expected) in [
            (r"\\?\D:\Project", r"D:\Project\src\file.rs"),
            (
                r"\\?\UNC\server\share\Project",
                r"\\server\share\Project\src\file.rs",
            ),
            (r"D:\", r"D:\src\file.rs"),
        ] {
            let paths = Paths::new(Path::new(root), vec!["src/file.rs".into()]);
            assert_eq!(paths.text(Format::Absolute), expected);
            assert_eq!(paths.text(Format::RepositoryRoot), "src/file.rs");
        }
    }
}
