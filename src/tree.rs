use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsStr,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Row {
    pub path: PathBuf,
    pub label: String,
    pub depth: usize,
    pub folder: bool,
    pub file_count: usize,
}

#[derive(Default)]
struct Node<'a> {
    children: BTreeMap<&'a OsStr, Node<'a>>,
    files: usize,
    index: usize,
}

pub(crate) enum Item<'a> {
    File {
        index: usize,
        parent: &'a Path,
        name: &'a OsStr,
    },
    Folder {
        path: PathBuf,
        label: String,
        files: usize,
    },
}

pub fn rows(paths: &[PathBuf], collapsed: &HashSet<PathBuf>) -> Vec<Row> {
    rows_from(paths.iter().map(PathBuf::as_path), collapsed)
}

pub fn rows_from<'a>(
    paths: impl Iterator<Item = &'a Path>,
    collapsed: &HashSet<PathBuf>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    visit(paths, collapsed, |depth, item| {
        rows.push(match item {
            Item::File { parent, name, .. } => Row {
                path: parent.join(name),
                label: name.to_string_lossy().into_owned(),
                depth,
                folder: false,
                file_count: 1,
            },
            Item::Folder { path, label, files } => Row {
                path,
                label,
                depth,
                folder: true,
                file_count: files,
            },
        });
    });
    rows
}

pub(crate) fn visit<'a>(
    paths: impl Iterator<Item = &'a Path>,
    collapsed: &HashSet<PathBuf>,
    mut row: impl FnMut(usize, Item<'_>),
) {
    let mut root = Node::default();
    let mut sorted: Vec<_> = paths.enumerate().collect();
    sorted.sort_unstable_by(|(a, left), (b, right)| left.cmp(right).then_with(|| b.cmp(a)));
    sorted.dedup_by_key(|(_, path)| *path);
    for (index, path) in sorted {
        let mut node = &mut root;
        for component in path.components() {
            node = node.children.entry(component.as_os_str()).or_default();
            node.files += 1;
        }
        node.index = index;
    }
    append(&root, Path::new(""), 0, collapsed, &mut row);
}

fn append(
    node: &Node<'_>,
    prefix: &Path,
    depth: usize,
    collapsed: &HashSet<PathBuf>,
    row: &mut impl FnMut(usize, Item<'_>),
) {
    let mut children: Vec<_> = node.children.iter().collect();
    children.sort_by_cached_key(|(name, child)| {
        (
            child.children.is_empty(),
            name.to_string_lossy().to_lowercase(),
        )
    });
    for (name, mut child) in children {
        if child.children.is_empty() {
            row(
                depth,
                Item::File {
                    index: child.index,
                    parent: prefix,
                    name,
                },
            );
            continue;
        }
        let mut path = prefix.join(name);
        let mut label = name.to_string_lossy().into_owned();
        let mut hidden = collapsed.contains(&path);
        while child.children.len() == 1 {
            let (next_name, next) = child.children.first_key_value().expect("one child");
            if next.children.is_empty() {
                break;
            }
            path.push(next_name);
            label.push('/');
            label.push_str(&next_name.to_string_lossy());
            hidden |= collapsed.contains(&path);
            child = next;
        }
        row(
            depth,
            Item::Folder {
                path: path.clone(),
                label,
                files: child.files,
            },
        );
        if !hidden {
            append(child, &path, depth + 1, collapsed, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_folders_keep_complete_paths_counts_and_collapse_state() {
        let paths = [
            "src/main.rs",
            "src/generated/schema/types.rs",
            "src/generated/schema/models.rs",
            "README.md",
            "src/main.rs",
        ]
        .map(PathBuf::from);
        let expanded = rows(&paths, &HashSet::new());
        assert_eq!(
            expanded
                .iter()
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>(),
            [
                "src",
                "generated/schema",
                "models.rs",
                "types.rs",
                "main.rs",
                "README.md"
            ]
        );
        assert_eq!(expanded[0].file_count, 3);
        assert_eq!(expanded[1].file_count, 2);
        assert_eq!(expanded[1].path, PathBuf::from("src/generated/schema"));
        let collapsed = rows(
            &paths,
            &HashSet::from([PathBuf::from("src/generated/schema")]),
        );
        assert_eq!(collapsed.len(), 4);
        assert_eq!(collapsed[2].label, "main.rs");
        assert_eq!(collapsed[2].depth, 1);
    }
}
