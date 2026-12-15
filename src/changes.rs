use crate::git::Change;
use std::{
    cmp::Ordering,
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum Key {
    Group(bool),
    Directory(PathBuf, bool),
    File(PathBuf),
}

impl Key {
    pub fn contains(&self, change: &Change) -> bool {
        match self {
            Self::File(path) => *path == change.path,
            Self::Group(untracked) => *untracked == change.untracked(),
            Self::Directory(path, untracked) => {
                *untracked == change.untracked() && change.path.starts_with(path)
            }
        }
    }
}

pub fn directory_grouping() -> bool {
    crate::settings::data_root()
        .and_then(|root| {
            let mut bytes = Vec::new();
            std::fs::File::open(root.join("changes-grouping.json"))
                .ok()?
                .take(33)
                .read_to_end(&mut bytes)
                .ok()?;
            (bytes.len() <= 32).then_some(bytes)
        })
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(false)
}

pub fn save_directory_grouping(grouped: bool) -> std::io::Result<()> {
    let root = crate::settings::data_root()
        .ok_or_else(|| std::io::Error::other("The application data directory is unavailable."))?;
    crate::persistence::write_json_atomic(&root.join("changes-grouping.json"), &grouped, 32)
}

#[derive(Default)]
pub struct Selection {
    pub selected: HashSet<Key>,
    pub cursor: Option<Key>,
    anchor: Option<Key>,
}

impl Selection {
    pub fn matcher(&self) -> impl Fn(&Change) -> bool + '_ {
        let mut groups = [false; 2];
        let mut files: HashSet<&Path> = HashSet::new();
        let mut folders = Vec::new();
        for key in &self.selected {
            match key {
                Key::Group(untracked) => groups[usize::from(*untracked)] = true,
                Key::File(path) => {
                    files.insert(path.as_path());
                }
                Key::Directory(path, untracked) => folders.push((path.as_path(), *untracked)),
            }
        }
        move |change| {
            groups[usize::from(change.untracked())]
                || files.contains(change.path.as_path())
                || folders.iter().any(|(path, untracked)| {
                    *untracked == change.untracked() && change.path.starts_with(path)
                })
        }
    }
    pub fn ordered_changes<'a>(
        &'a self,
        changes: &'a [Change],
        order: &'a [usize],
    ) -> impl Iterator<Item = &'a Change> {
        let selected = self.matcher();
        order
            .iter()
            .map(|index| &changes[*index])
            .filter(|change| !change.untracked())
            .chain(
                order
                    .iter()
                    .map(|index| &changes[*index])
                    .filter(|change| change.untracked()),
            )
            .filter(move |change| selected(change))
    }
    pub fn changes<'a>(&'a self, changes: &'a [Change]) -> impl Iterator<Item = &'a Change> {
        let selected = self.matcher();
        changes.iter().filter(move |change| selected(change))
    }
    pub fn context(&mut self, key: Key) {
        if !self.selected.contains(&key) {
            self.selected.clear();
            self.selected.insert(key.clone());
            self.anchor = Some(key.clone());
        }
        self.cursor = Some(key);
    }
    pub fn choose(&mut self, rows: &[Key], index: usize, extend: bool, toggle: bool) {
        self.choose_by(
            rows.len(),
            index,
            extend,
            toggle,
            |key| rows.iter().position(|row| row == key),
            |index| rows[index].clone(),
        );
    }

    pub fn choose_by(
        &mut self,
        count: usize,
        index: usize,
        extend: bool,
        toggle: bool,
        position: impl Fn(&Key) -> Option<usize>,
        key_at: impl Fn(usize) -> Key,
    ) {
        if index >= count {
            return;
        }
        let key = key_at(index);
        if extend {
            let anchor = self
                .anchor
                .as_ref()
                .or(self.cursor.as_ref())
                .and_then(position)
                .unwrap_or(index);
            if !toggle {
                self.selected.clear();
            }
            self.selected
                .extend((anchor.min(index)..=anchor.max(index)).map(&key_at));
            self.anchor = Some(key_at(anchor));
        } else {
            if toggle {
                if !self.selected.remove(&key) {
                    self.selected.insert(key.clone());
                }
            } else {
                self.selected.clear();
                self.selected.insert(key.clone());
            }
            self.anchor = Some(key.clone());
        }
        self.cursor = Some(key);
    }

    pub fn retain(&mut self, mut valid: impl FnMut(&Key) -> bool) {
        self.selected.retain(|key| valid(key));
        if self.cursor.as_ref().is_some_and(|key| !valid(key)) {
            self.cursor = None;
        }
        if self.anchor.as_ref().is_some_and(|key| !valid(key)) {
            self.anchor = None;
        }
    }
}

/// FileNameComparator and ChangesComparator in Rebased use natural basename order.
/// Encode each path once so comparisons do not allocate or parse integer values.
pub fn flat_order(changes: &[Change]) -> Vec<usize> {
    let capacity = changes
        .iter()
        .map(|change| change.path.to_string_lossy().encode_utf16().count())
        .sum();
    let mut text = Vec::with_capacity(capacity);
    let mut keys = Vec::with_capacity(changes.len());
    for change in changes {
        let start = text.len();
        text.extend(
            change
                .path
                .to_string_lossy()
                .encode_utf16()
                .map(|c| if c == 92 { 47 } else { c }),
        );
        let end = text.len();
        let name = text[start..end]
            .iter()
            .rposition(|c| *c == 47)
            .map_or(start, |i| start + i + 1);
        keys.push((start, name, end));
    }
    let mut order: Vec<_> = (0..changes.len()).collect();
    order.sort_by(|a, b| {
        let (start_a, name_a, end_a) = keys[*a];
        let (start_b, name_b, end_b) = keys[*b];
        natural(&text[name_a..end_a], &text[name_b..end_b], true)
            .then_with(|| hierarchical(&text[start_a..end_a], &text[start_b..end_b]))
    });
    order
}

fn hierarchical(a: &[u16], b: &[u16]) -> Ordering {
    let mut a = a.split(|c| *c == 47).peekable();
    let mut b = b.split(|c| *c == 47).peekable();
    loop {
        match (a.next(), b.next()) {
            (Some(x), Some(y)) => {
                let order = b
                    .peek()
                    .is_some()
                    .cmp(&a.peek().is_some())
                    .then_with(|| natural(x, y, true));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
        }
    }
}

// Ported from NaturalComparator.naturalCompare(ignoreCase=true, likeFileNames=true).
fn natural(a: &[u16], b: &[u16], ignore_case: bool) -> Ordering {
    natural_compare(a, b, ignore_case, true)
}

pub(crate) fn natural_reference(a: &[u16], b: &[u16]) -> Ordering {
    natural_compare(a, b, true, false)
}

fn natural_compare(a: &[u16], b: &[u16], ignore_case: bool, like_file_names: bool) -> Ordering {
    let digit = |c: u16| (48..=57).contains(&c);
    let skip = |s: &[u16], mut i: usize, c| {
        while s.get(i) == Some(&c) {
            i += 1;
        }
        i
    };
    let end = |s: &[u16], mut i: usize| {
        while s.get(i).is_some_and(|c| digit(*c)) {
            i += 1;
        }
        i
    };
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (x, y) = (a[i], b[j]);
        if (digit(x) || x == 32) && (digit(y) || y == 32) {
            let (start_a, start_b) = (skip(a, skip(a, i, 32), 48), skip(b, skip(b, j, 32), 48));
            let (end_a, end_b) = (end(a, start_a), end(b, start_b));
            let order = (end_a - start_a)
                .cmp(&(end_b - start_b))
                .then_with(|| a[start_a..end_a].cmp(&b[start_b..end_b]))
                .then_with(|| (end_a - i).cmp(&(end_b - j)))
                .then_with(|| a[i..start_a].cmp(&b[j..start_b]));
            if order != Ordering::Equal {
                return order;
            }
            i = end_a;
            j = end_b;
        } else {
            let (x, y) = if like_file_names && x == 45 && y != 95 {
                (95, y)
            } else if like_file_names && y == 45 && x != 95 {
                (x, 95)
            } else {
                (x, y)
            };
            let order = compare_char(x, y, ignore_case);
            if order != Ordering::Equal {
                return order;
            }
            i += 1;
            j += 1;
        }
    }
    let order = (a.len() - i).cmp(&(b.len() - j));
    if order == Ordering::Equal && ignore_case {
        natural_compare(a, b, false, like_file_names)
    } else {
        order
    }
}

fn compare_char(a: u16, b: u16, ignore_case: bool) -> Ordering {
    if a == 32 && (33..48).contains(&b) {
        return Ordering::Greater;
    }
    if b == 32 && (33..48).contains(&a) {
        return Ordering::Less;
    }
    if a == b || !ignore_case {
        return a.cmp(&b);
    }
    let upper = |unit: u16| {
        char::from_u32(unit as u32)
            .and_then(|c| {
                let mut mapped = c.to_uppercase();
                let first = mapped.next();
                if mapped.next().is_none() { first } else { None }
            })
            .filter(|c| c.len_utf16() == 1)
            .map_or(unit, |c| c as u16)
    };
    let lower = |unit: u16| {
        char::from_u32(unit as u32)
            .and_then(|c| c.to_lowercase().next())
            .filter(|c| c.len_utf16() == 1)
            .map_or(unit, |c| c as u16)
    };
    let (a, b) = (upper(a), upper(b));
    if a == b {
        Ordering::Equal
    } else {
        lower(a).cmp(&lower(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_selection_matches_hidden_descendants_and_respects_change_groups() {
        let changes = [
            ("src/a.rs", false),
            ("src/nested/b.rs", false),
            ("src/new.rs", true),
            ("src2/c.rs", false),
        ]
        .map(|(path, untracked)| Change {
            path: path.into(),
            original_path: None,
            index: if untracked { b'?' } else { b' ' },
            worktree: if untracked { b'?' } else { b'M' },
        });
        let mut selection = Selection::default();
        selection.context(Key::Directory("src".into(), false));
        assert_eq!(
            selection
                .changes(&changes)
                .map(|change| change.path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("src/a.rs"), Path::new("src/nested/b.rs")]
        );
        selection
            .selected
            .insert(Key::Directory("src".into(), true));
        selection.selected.insert(Key::File("src/a.rs".into()));
        assert_eq!(selection.changes(&changes).count(), 3);
    }

    #[test]
    fn copied_selection_follows_group_and_natural_row_order_including_hidden_descendants() {
        let changes =
            [("z.rs", false), ("src/a.rs", true), ("README.md", false)].map(|(path, untracked)| {
                Change {
                    path: path.into(),
                    original_path: None,
                    index: if untracked { b'?' } else { b' ' },
                    worktree: if untracked { b'?' } else { b'M' },
                }
            });
        let order = flat_order(&changes);
        let mut selection = Selection::default();
        selection
            .selected
            .extend([Key::Group(false), Key::Group(true)]);
        assert_eq!(
            selection
                .ordered_changes(&changes, &order)
                .map(|change| change.path.as_path())
                .collect::<Vec<_>>(),
            ["README.md", "z.rs", "src/a.rs"].map(std::path::Path::new)
        );
        selection.selected =
            HashSet::from([Key::File("src/a.rs".into()), Key::File("z.rs".into())]);
        assert_eq!(
            selection
                .ordered_changes(&changes, &order)
                .map(|change| change.path.as_path())
                .collect::<Vec<_>>(),
            ["z.rs", "src/a.rs"].map(std::path::Path::new)
        );
    }

    #[test]
    fn flattened_changes_sort_by_natural_name_then_parent_path() {
        let paths = [
            "README.md",
            "src/main.rs",
            "z/test10.rs",
            "b/test2.rs",
            "a/test2.rs",
            "test2.rs",
            "test02.rs",
        ];
        let changes: Vec<_> = paths
            .iter()
            .map(|path| Change {
                path: (*path).into(),
                original_path: None,
                index: b' ',
                worktree: b'M',
            })
            .collect();
        let names: Vec<_> = flat_order(&changes)
            .iter()
            .map(|index| paths[*index])
            .collect();
        assert_eq!(
            names,
            [
                "src/main.rs",
                "README.md",
                "a/test2.rs",
                "b/test2.rs",
                "test2.rs",
                "test02.rs",
                "z/test10.rs"
            ]
        );
        let cmp = |a: &str, b: &str| {
            natural(
                &a.encode_utf16().collect::<Vec<_>>(),
                &b.encode_utf16().collect::<Vec<_>>(),
                true,
            )
        };
        assert_eq!(
            cmp("file99999999999999999999", "file100000000000000000000"),
            Ordering::Less
        );
        assert_eq!(cmp("Файл2", "файл10"), Ordering::Less);
        assert_eq!(cmp("a-b", "a_b"), Ordering::Less);
    }

    #[test]
    fn range_selection_keeps_anchor_when_reversing_and_survives_refresh() {
        let rows: Vec<_> = ["a", "b", "c", "d"]
            .iter()
            .map(|path| Key::File((*path).into()))
            .collect();
        let mut selection = Selection::default();
        selection.choose(&rows, 1, false, false);
        selection.choose(&rows, 3, true, false);
        assert_eq!(selection.selected.len(), 3);
        selection.choose(&rows, 0, true, false);
        assert_eq!(
            selection.selected,
            HashSet::from([rows[0].clone(), rows[1].clone()])
        );
        selection.choose(&rows, 3, false, true);
        selection.retain(|key| *key != rows[1]);
        assert_eq!(
            selection.selected,
            HashSet::from([rows[0].clone(), rows[3].clone()])
        );
        assert_eq!(selection.cursor, Some(rows[3].clone()));
    }

    #[test]
    fn context_click_keeps_selected_members_and_range_anchor_but_replaces_an_outside_selection() {
        let rows: Vec<_> = ["a", "b", "c", "d"]
            .map(|path| Key::File(path.into()))
            .into();
        let mut selection = Selection::default();
        selection.choose(&rows, 0, false, false);
        selection.choose(&rows, 2, true, false);
        selection.context(rows[1].clone());
        assert_eq!(selection.selected.len(), 3);
        assert_eq!(selection.cursor, Some(rows[1].clone()));
        selection.choose(&rows, 3, true, false);
        assert_eq!(selection.selected.len(), 4);
        selection.choose(&rows, 0, false, false);
        selection.context(rows[2].clone());
        assert_eq!(selection.selected, HashSet::from([rows[2].clone()]));
        selection.choose(&rows, 3, true, false);
        assert_eq!(
            selection.selected,
            HashSet::from([rows[2].clone(), rows[3].clone()])
        );
    }
}
