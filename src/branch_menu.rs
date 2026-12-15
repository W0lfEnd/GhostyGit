use crate::favorites::Favorites;
use crate::navigation::Branch;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::Path,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Preferences {
    pub filter_actions: bool,
    pub size: Option<[f32; 2]>,
    #[serde(default = "enabled")]
    pub group_by_directory: bool,
    #[serde(default = "enabled")]
    pub show_recent: bool,
    #[serde(default = "enabled")]
    pub show_tags: bool,
}

fn enabled() -> bool {
    true
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            filter_actions: true,
            size: None,
            group_by_directory: true,
            show_recent: true,
            show_tags: true,
        }
    }
}

impl Preferences {
    pub fn load(project: &Path) -> Self {
        Self::try_load(project).unwrap_or_default()
    }

    pub fn try_load(project: &Path) -> io::Result<Self> {
        let path = crate::settings::PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("branches.json");
        match Self::read(&path, &crate::settings::project_key(project)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            other => other,
        }
    }

    fn read(path: &Path, key: &str) -> io::Result<Self> {
        let mut bytes = Vec::new();
        fs::File::open(path)?.take(4097).read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err(io::Error::other(
                "The branch preferences exceed their size limit.",
            ));
        }
        let (project, preferences): (String, Self) = serde_json::from_slice(&bytes)?;
        if project != key
            || preferences.size.is_some_and(|size| {
                !size
                    .iter()
                    .all(|v| v.is_finite() && (200.0..=4096.0).contains(v))
            })
        {
            return Err(io::Error::other(
                "The branch preferences are invalid for this project.",
            ));
        }
        Ok(preferences)
    }

    pub fn save(self, project: &Path) -> io::Result<()> {
        Self::try_load(project)?;
        let path = crate::settings::PushPreferences::location(project)
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))?
            .with_extension("branches.json");
        self.write(&path, &crate::settings::project_key(project))
    }

    fn write(self, path: &Path, key: &str) -> io::Result<()> {
        crate::persistence::write_json_atomic(path, &(key, self), 4096)
    }
}

impl crate::persistence::Stored for Preferences {
    fn save(&self, project: &Path) -> io::Result<()> {
        Preferences::save(*self, project)
    }
}

pub const ACTIONS: [(&str, &str, &str); 4] = [
    ("Commit…", "commit", "Ctrl+K"),
    ("New Branch…", "add", "Ctrl+Alt+N"),
    ("New Worktree…", "worktree", ""),
    ("Checkout Tag or Revision…", "", ""),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Recent,
    Local,
    Remote,
    Tags,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Local => "Local",
            Self::Remote => "Remote",
            Self::Tags => "Tags",
        }
    }
}

pub fn folder_key(branch: &Branch, end: usize, group: Group) -> std::borrow::Cow<'_, str> {
    let reference = folder_reference(branch, end);
    if group == Group::Recent {
        format!("recent:{reference}").into()
    } else {
        reference.into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Action(usize),
    Branch { index: usize, row: usize },
    Node { row: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Group(Group),
    Folder {
        index: usize,
        start: usize,
        end: usize,
        depth: usize,
        expanded: bool,
        group: Group,
    },
    Branch {
        index: usize,
        cursor: usize,
        depth: usize,
        start: usize,
        group: Group,
    },
}

pub struct Options<'a> {
    pub query: &'a str,
    pub preferences: &'a Preferences,
    pub favorites: &'a Favorites,
    pub local: bool,
    pub remote: bool,
    pub recent_open: bool,
    pub tags_open: bool,
    pub recent: &'a [usize],
    pub previous: Option<usize>,
    pub expanded: &'a BTreeSet<String>,
}

#[derive(Default)]
pub struct Model {
    pub actions: [bool; 4],
    pub rows: Vec<Row>,
    pub keys: Vec<Key>,
    pub preferred: usize,
    key_groups: Vec<Group>,
    filtering: bool,
}

#[derive(Default)]
struct Node<'a> {
    index: usize,
    start: usize,
    end: usize,
    children: Vec<usize>,
    lookup: BTreeMap<&'a str, usize>,
}

pub fn folder_reference(branch: &Branch, end: usize) -> &str {
    &branch.reference[..branch.reference.len() - branch.name.len() + end]
}

impl Model {
    pub fn build_tree(branches: &[Branch], options: &Options<'_>) -> Self {
        let query = options.query.to_lowercase();
        let mut model = Self {
            filtering: !query.is_empty(),
            ..Self::default()
        };
        for (index, (label, _, _)) in ACTIONS.iter().enumerate() {
            model.actions[index] =
                !options.preferences.filter_actions || matches_search(label, &query);
            if model.actions[index] && (options.preferences.filter_actions || query.is_empty()) {
                model.keys.push(Key::Action(index));
                model.key_groups.push(Group::Local);
            }
        }
        let first_branch = model.keys.len();
        let names: Vec<Vec<u16>> = branches
            .iter()
            .map(|branch| branch.name.encode_utf16().collect())
            .collect();
        let favorites: Vec<bool> = branches
            .iter()
            .map(|branch| options.favorites.contains(branch))
            .collect();
        let mut current = None;
        for group in [Group::Recent, Group::Local, Group::Remote, Group::Tags] {
            let mut indices: Vec<usize> = branches
                .iter()
                .enumerate()
                .filter(|(index, branch)| {
                    let recent = branch.local
                        && options.preferences.show_recent
                        && options.recent.contains(index);
                    (match group {
                        Group::Recent => recent,
                        Group::Local => branch.local && (query.is_empty() || !recent),
                        Group::Remote => !branch.local && !branch.tag,
                        Group::Tags => branch.tag && options.preferences.show_tags,
                    }) && matches_search(&branch.name, &query)
                })
                .map(|(index, _)| index)
                .collect();
            if group == Group::Recent {
                indices.sort_by_key(|index| {
                    options
                        .recent
                        .iter()
                        .position(|recent| recent == index)
                        .unwrap_or(usize::MAX)
                });
            } else {
                indices.sort_by(|a, b| {
                    let rank = |index: usize| {
                        (
                            !branches[index].current,
                            !favorites[index],
                            !(options.preferences.group_by_directory
                                && branches[index].name.contains('/')),
                        )
                    };
                    rank(*a)
                        .cmp(&rank(*b))
                        .then_with(|| crate::changes::natural_reference(&names[*a], &names[*b]))
                });
            }
            if indices.is_empty() {
                continue;
            }
            model.add_node(Row::Group(group), group);
            let visible = match group {
                Group::Recent => options.recent_open,
                Group::Local => options.local,
                Group::Remote => options.remote,
                Group::Tags => options.tags_open,
            };
            if !options.preferences.group_by_directory {
                for index in indices {
                    model.add_branch(branches, index, visible, 1, 0, group, &mut current);
                }
                continue;
            }
            let mut nodes = vec![Node::default()];
            for index in indices {
                let mut parent = 0;
                let mut start = 0;
                for part in branches[index].name.split('/') {
                    let end = start + part.len();
                    let node = if let Some(node) = nodes[parent].lookup.get(part) {
                        *node
                    } else {
                        let node = nodes.len();
                        nodes.push(Node {
                            index,
                            start,
                            end,
                            ..Node::default()
                        });
                        nodes[parent].children.push(node);
                        nodes[parent].lookup.insert(part, node);
                        node
                    };
                    parent = node;
                    start = end + 1;
                }
            }
            for index in 1..nodes.len() {
                let mut children = std::mem::take(&mut nodes[index].children);
                children.sort_by_key(|child| {
                    let node = &nodes[*child];
                    if !node.children.is_empty() {
                        1
                    } else if branches[node.index].current || favorites[node.index] {
                        0
                    } else {
                        2
                    }
                });
                nodes[index].children = children;
            }
            let mut stack: Vec<_> = nodes[0]
                .children
                .iter()
                .rev()
                .map(|node| (*node, 1, visible))
                .collect();
            while let Some((node, depth, visible)) = stack.pop() {
                let node = &nodes[node];
                if node.children.is_empty() {
                    model.add_branch(
                        branches,
                        node.index,
                        visible,
                        depth,
                        node.start,
                        group,
                        &mut current,
                    );
                } else {
                    let expanded = options
                        .expanded
                        .contains(folder_key(&branches[node.index], node.end, group).as_ref());
                    if visible {
                        model.add_node(
                            Row::Folder {
                                index: node.index,
                                start: node.start,
                                end: node.end,
                                depth,
                                expanded,
                                group,
                            },
                            group,
                        );
                    }
                    stack.extend(
                        node.children
                            .iter()
                            .rev()
                            .map(|child| (*child, depth + 1, visible && expanded)),
                    );
                }
            }
        }
        let preferred = options.previous.and_then(|previous| {
            model
                .keys
                .iter()
                .position(|key| matches!(key, Key::Branch { index, .. } if *index == previous))
        });
        model.preferred = if !query.is_empty() && first_branch > 0 {
            0
        } else {
            preferred
                .or(current)
                .or_else(|| {
                    (!query.is_empty())
                        .then(|| {
                            model
                                .keys
                                .iter()
                                .position(|key| matches!(key, Key::Branch { .. }))
                        })
                        .flatten()
                })
                .unwrap_or(0)
                .min(model.keys.len().saturating_sub(1))
        };
        model
    }

    fn add_node(&mut self, row: Row, group: Group) {
        if !self.filtering {
            self.keys.push(Key::Node {
                row: self.rows.len(),
            });
            self.key_groups.push(group);
        }
        self.rows.push(row);
    }

    pub fn row(&self, cursor: usize) -> Option<usize> {
        match self.keys.get(cursor) {
            Some(Key::Branch { row, .. } | Key::Node { row }) if *row != usize::MAX => Some(*row),
            _ => None,
        }
    }

    pub fn navigate(&self, cursor: usize, delta: isize) -> usize {
        if self.keys.is_empty() {
            return 0;
        }
        let cursor = cursor.min(self.keys.len() - 1);
        let selectable = |index: usize| {
            self.filtering
                || !matches!(
                    self.keys[index],
                    Key::Branch {
                        row: usize::MAX,
                        ..
                    }
                )
        };
        if delta == 0 {
            return if selectable(cursor) {
                cursor
            } else {
                (cursor..self.keys.len())
                    .find(|index| selectable(*index))
                    .unwrap_or(0)
            };
        }
        let mut remaining = delta.unsigned_abs();
        let mut target = cursor;
        if delta > 0 {
            for index in cursor + 1..self.keys.len() {
                if selectable(index) {
                    target = index;
                    remaining -= 1;
                    if remaining == 0 {
                        return target;
                    }
                }
            }
            if delta == 1 {
                return (0..=cursor).find(|index| selectable(*index)).unwrap_or(0);
            }
        } else {
            for index in (0..cursor).rev() {
                if selectable(index) {
                    target = index;
                    remaining -= 1;
                    if remaining == 0 {
                        return target;
                    }
                }
            }
            if delta == -1 {
                return (cursor..self.keys.len())
                    .rev()
                    .find(|index| selectable(*index))
                    .unwrap_or(0);
            }
        }
        target
    }

    pub fn parent(&self, row: usize) -> Option<usize> {
        let depth = |row: &Row| match row {
            Row::Group(_) => 0,
            Row::Folder { depth, .. } | Row::Branch { depth, .. } => *depth,
        };
        let current = depth(self.rows.get(row)?);
        if current == 0 {
            return None;
        }
        self.rows[..row]
            .iter()
            .rposition(|row| depth(row) < current)
    }

    pub fn child(&self, row: usize) -> Option<usize> {
        ((row + 1) < self.rows.len() && self.parent(row + 1) == Some(row)).then_some(row + 1)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_branch(
        &mut self,
        branches: &[Branch],
        index: usize,
        visible: bool,
        depth: usize,
        start: usize,
        group: Group,
        current: &mut Option<usize>,
    ) {
        let cursor = self.keys.len();
        if branches[index].local && branches[index].current && current.is_none() {
            *current = Some(cursor);
        }
        self.keys.push(Key::Branch {
            index,
            row: if visible { self.rows.len() } else { usize::MAX },
        });
        self.key_groups.push(group);
        if visible {
            self.rows.push(Row::Branch {
                index,
                cursor,
                depth,
                start,
                group,
            });
        }
    }

    pub fn key_group(&self, cursor: usize) -> Option<Group> {
        if matches!(
            self.keys.get(cursor),
            Some(Key::Branch { .. } | Key::Node { .. })
        ) {
            self.key_groups.get(cursor).copied()
        } else {
            None
        }
    }

    pub fn action_cursor(&self, action: usize) -> Option<usize> {
        self.keys
            .iter()
            .take(4)
            .position(|key| *key == Key::Action(action))
    }

    #[cfg(test)]
    fn build(
        branches: &[Branch],
        query: &str,
        filter_actions: bool,
        local: bool,
        remote: bool,
    ) -> Self {
        Self::build_tree(
            branches,
            &Options {
                query,
                preferences: &Preferences {
                    filter_actions,
                    group_by_directory: false,
                    ..Preferences::default()
                },
                favorites: &Favorites::default(),
                local,
                remote,
                recent_open: true,
                tags_open: false,
                recent: &[],
                previous: None,
                expanded: &BTreeSet::new(),
            },
        )
    }
}

fn matches_search(value: &str, query: &str) -> bool {
    let mut chars = value.chars().flat_map(char::to_lowercase);
    query.chars().all(|needle| chars.any(|ch| ch == needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn detached_head_without_a_previous_local_branch_starts_at_the_first_action() {
        let mut tag = branch("release", false, true);
        tag.tag = true;
        tag.reference = "refs/tags/release".into();
        let branches = [branch("main", true, false), tag];
        let model = Model::build(&branches, "", false, true, false);
        assert_eq!(model.keys[model.preferred], Key::Action(0));
        let empty = Model::build(&[], "", true, true, false);
        assert_eq!(empty.keys[empty.preferred], Key::Action(0));
    }

    #[test]
    fn normal_navigation_visits_visible_folders_and_wraps_without_entering_hidden_leaves() {
        let branches = [
            branch("main", true, true),
            branch("feature/a", true, false),
            branch("feature/b", true, false),
            branch("origin/main", false, false),
        ];
        let options = Options {
            query: "",
            preferences: &Preferences::default(),
            favorites: &Favorites::default(),
            local: true,
            remote: false,
            recent_open: true,
            tags_open: false,
            recent: &[],
            previous: None,
            expanded: &BTreeSet::new(),
        };
        let model = Model::build_tree(&branches, &options);
        let current = model.preferred;
        let folder = model.navigate(current, 1);
        assert!(matches!(model.keys[folder], Key::Node { row: 2 }));
        let remote = model.navigate(folder, 1);
        assert!(matches!(model.keys[remote], Key::Node { row: 3 }));
        assert_eq!(model.rows[3], Row::Group(Group::Remote));
        assert_eq!(model.navigate(remote, 1), 0);
        assert_eq!(model.navigate(0, -1), remote);
        assert_eq!(model.navigate(current, 100), remote);
        assert_eq!(model.navigate(current, -100), 0);
        assert_eq!(model.child(2), None);
        assert_eq!(model.parent(2), Some(0));
        assert_eq!(model.parent(0), None);
        let expanded = BTreeSet::from(["refs/heads/feature".into()]);
        let model = Model::build_tree(
            &branches,
            &Options {
                expanded: &expanded,
                ..options
            },
        );
        let first = model.navigate(folder, 1);
        assert!(matches!(
            model.keys[first],
            Key::Branch { index: 1, row: 3 }
        ));
        assert_eq!(model.parent(3), Some(2));
        assert_eq!(model.child(2), Some(3));
    }

    #[test]
    fn filtered_navigation_skips_nodes_and_retains_collapsed_matching_leaves() {
        let branches = [
            branch("main", true, true),
            branch("feature/a", true, false),
            branch("feature/b", true, false),
        ];
        let preferences = Preferences {
            filter_actions: false,
            ..Preferences::default()
        };
        let options = Options {
            query: "feature",
            preferences: &preferences,
            favorites: &Favorites::default(),
            local: false,
            remote: false,
            recent_open: true,
            tags_open: false,
            recent: &[],
            previous: None,
            expanded: &BTreeSet::new(),
        };
        let model = Model::build_tree(&branches, &options);
        assert_eq!(model.rows, [Row::Group(Group::Local)]);
        assert_eq!(
            model.keys,
            [
                Key::Branch {
                    index: 1,
                    row: usize::MAX
                },
                Key::Branch {
                    index: 2,
                    row: usize::MAX
                }
            ]
        );
        assert_eq!(model.navigate(0, 1), 1);
        assert_eq!(model.navigate(1, 1), 0);
        assert_eq!(model.navigate(0, -1), 1);
        assert_eq!(model.navigate(0, 10), 1);
        let unfiltered = Model::build_tree(
            &branches,
            &Options {
                query: "",
                ..options
            },
        );
        assert_eq!(
            &unfiltered.keys[..4],
            &[
                Key::Action(0),
                Key::Action(1),
                Key::Action(2),
                Key::Action(3)
            ]
        );
    }

    #[test]
    fn normal_folder_parents_keep_recent_local_and_tag_namespaces_separate() {
        let mut tag = branch("feature/ї", false, false);
        tag.tag = true;
        tag.reference = "refs/tags/feature/ї".into();
        let branches = [branch("feature/ї", true, true), tag];
        let model = Model::build_tree(
            &branches,
            &Options {
                query: "",
                preferences: &Preferences::default(),
                favorites: &Favorites::default(),
                local: true,
                remote: false,
                recent_open: true,
                tags_open: true,
                recent: &[0],
                previous: None,
                expanded: &BTreeSet::from([
                    "recent:refs/heads/feature".into(),
                    "refs/heads/feature".into(),
                    "refs/tags/feature".into(),
                ]),
            },
        );
        for group in [Group::Recent, Group::Local, Group::Tags] {
            let cursor = model
                .keys
                .iter()
                .enumerate()
                .position(|(cursor, key)| {
                    matches!(key, Key::Branch { .. }) && model.key_group(cursor) == Some(group)
                })
                .unwrap();
            let row = model.row(cursor).unwrap();
            let folder = model.parent(row).unwrap();
            let header = model.parent(folder).unwrap();
            assert_eq!(model.rows[header], Row::Group(group));
            assert_eq!(model.child(folder), Some(row));
            assert_eq!(model.parent(header), None);
        }
    }

    #[test]
    fn recent_order_duplicates_local_only_without_search_and_selects_previous() {
        let branches = [
            branch("alpha", true, false),
            branch("main", true, true),
            branch("zeta", true, false),
        ];
        let preferences = Preferences {
            group_by_directory: false,
            ..Preferences::default()
        };
        let favorites = Favorites::default();
        let expanded = BTreeSet::new();
        let mut options = Options {
            query: "",
            preferences: &preferences,
            favorites: &favorites,
            local: true,
            remote: false,
            recent_open: true,
            tags_open: false,
            recent: &[2, 0],
            previous: Some(0),
            expanded: &expanded,
        };
        let entries = |model: &Model| {
            model
                .keys
                .iter()
                .enumerate()
                .filter_map(|(cursor, key)| match key {
                    Key::Branch { index, .. } => Some((*index, model.key_group(cursor).unwrap())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let model = Model::build_tree(&branches, &options);
        assert_eq!(
            entries(&model),
            [
                (2, Group::Recent),
                (0, Group::Recent),
                (1, Group::Local),
                (0, Group::Local),
                (2, Group::Local)
            ]
        );
        assert!(matches!(
            model.keys[model.preferred],
            Key::Branch { index: 0, .. }
        ));
        assert_eq!(model.key_group(model.preferred), Some(Group::Recent));
        options.query = "a";
        let model = Model::build_tree(&branches, &options);
        assert_eq!(
            entries(&model),
            [(2, Group::Recent), (0, Group::Recent), (1, Group::Local)]
        );
        let preferences = Preferences {
            show_recent: false,
            ..preferences
        };
        options.preferences = &preferences;
        assert_eq!(
            entries(&Model::build_tree(&branches, &options)),
            [(1, Group::Local), (0, Group::Local), (2, Group::Local)]
        );
    }

    #[test]
    fn tag_and_recent_folders_have_independent_expansion_and_keyboard_entries() {
        let mut tag = branch("release/ї", false, false);
        tag.tag = true;
        tag.reference = "refs/tags/release/ї".into();
        let branches = [branch("release/ї", true, true), tag];
        let preferences = Preferences::default();
        let favorites = Favorites::default();
        let expanded = BTreeSet::from([
            "recent:refs/heads/release".into(),
            "refs/tags/release".into(),
        ]);
        let options = Options {
            query: "",
            preferences: &preferences,
            favorites: &favorites,
            local: true,
            remote: false,
            recent_open: true,
            tags_open: true,
            recent: &[0],
            previous: None,
            expanded: &expanded,
        };
        let model = Model::build_tree(&branches, &options);
        assert!(model.rows.iter().any(|row| matches!(
            row,
            Row::Branch {
                index: 0,
                group: Group::Recent,
                ..
            }
        )));
        assert!(!model.rows.iter().any(|row| matches!(
            row,
            Row::Branch {
                group: Group::Local,
                ..
            }
        )));
        assert!(model.rows.iter().any(|row| matches!(
            row,
            Row::Branch {
                index: 1,
                group: Group::Tags,
                ..
            }
        )));
        assert!(model.keys.iter().enumerate().any(|(cursor, key)| matches!(
            key,
            Key::Branch {
                index: 0,
                row: usize::MAX
            }
        ) && model.key_group(cursor)
            == Some(Group::Local)));
        let preferences = Preferences {
            show_tags: false,
            ..preferences
        };
        let model = Model::build_tree(
            &branches,
            &Options {
                preferences: &preferences,
                ..options
            },
        );
        assert!(
            !model
                .keys
                .iter()
                .any(|key| matches!(key, Key::Branch { index: 1, .. }))
        );
    }

    #[test]
    fn old_preferences_enable_tags_and_recent_while_explicit_choices_survive() {
        let old: Preferences =
            serde_json::from_str(r#"{"filter_actions":true,"size":null}"#).unwrap();
        assert!(old.show_recent && old.show_tags && old.group_by_directory);
        let saved = Preferences {
            show_tags: false,
            show_recent: false,
            ..old
        };
        let loaded: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(!loaded.show_recent && !loaded.show_tags);
    }

    #[test]
    fn preferences_keep_size_and_filter_with_project_and_size_bounds() {
        let path = std::env::temp_dir().join(format!(
            "rustgit-branches-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        Preferences {
            filter_actions: false,
            size: Some([500., 600.]),
            ..Preferences::default()
        }
        .write(&path, "one")
        .unwrap();
        let loaded = Preferences::read(&path, "one").unwrap();
        assert!(!loaded.filter_actions);
        assert_eq!(loaded.size, Some([500., 600.]));
        assert!(Preferences::read(&path, "two").is_err());
        fs::write(
            &path,
            b"[\"one\",{\"filter_actions\":true,\"size\":[-1,600]}]",
        )
        .unwrap();
        assert!(Preferences::read(&path, "one").is_err());
        fs::write(&path, vec![b' '; 4097]).unwrap();
        assert!(Preferences::read(&path, "one").is_err());
        fs::remove_file(path).unwrap();
        assert!(Preferences::default().filter_actions);
    }

    fn branch(name: &str, local: bool, current: bool) -> Branch {
        Branch {
            tag: false,
            reference: format!("refs/{}/{}", if local { "heads" } else { "remotes" }, name),
            name: name.into(),
            id: String::new(),
            local,
            current,
            upstream: String::new(),
            ahead: 0,
            behind: 0,
        }
    }

    #[test]
    fn search_selects_actions_and_matches_unicode_branches() {
        let branches = [
            branch("main", true, true),
            branch("feature/Їжак", true, false),
        ];
        let model = Model::build(&branches, "nwbr", true, true, false);
        assert_eq!(model.keys, [Key::Action(1)]);
        assert!(model.rows.is_empty());
        let model = Model::build(&branches, "ЇЖ", true, false, false);
        assert_eq!(
            model.keys,
            [Key::Branch {
                index: 1,
                row: usize::MAX
            }]
        );
        assert_eq!(model.rows[0], Row::Group(Group::Local));
    }

    #[test]
    fn disabled_action_filter_keeps_actions_visible_and_skips_their_keyboard_selection() {
        let branches = [branch("new-branch", true, false)];
        let model = Model::build(&branches, "new", false, true, false);
        assert_eq!(model.actions, [true; 4]);
        assert_eq!(model.keys, [Key::Branch { index: 0, row: 1 }]);
        assert_eq!(model.action_cursor(1), None);
        let empty = Model::build(&branches, "absent", false, true, false);
        assert!(empty.keys.is_empty());
    }

    #[test]
    fn current_selection_and_collapsed_groups_match_the_tree() {
        let branches = [
            branch("a", true, false),
            branch("main", true, true),
            branch("origin/main", false, false),
        ];
        let model = Model::build(&branches, "", true, true, false);
        assert_eq!(model.preferred, 5);
        assert_eq!(model.rows.last(), Some(&Row::Group(Group::Remote)));
        let model = Model::build(&branches, "main", true, false, false);
        assert_eq!(model.keys.len(), 2);
        assert_eq!(model.rows.len(), 2);
    }

    #[test]
    fn large_tree_keeps_only_indices_for_navigation_and_paint() {
        let branches: Vec<_> = (0..10_000)
            .map(|i| branch(&format!("branch/{i:05}"), true, i == 9999))
            .collect();
        let model = Model::build(&branches, "", true, true, false);
        assert_eq!(model.keys.len(), 10_005);
        assert_eq!(model.rows.len(), 10_001);
        assert_eq!(model.preferred, 5);
        assert_eq!(
            model.keys[model.preferred],
            Key::Branch {
                index: 9999,
                row: 1
            }
        );
        assert!(std::mem::size_of::<Key>() + std::mem::size_of::<Row>() <= 80);
    }

    #[test]
    fn grouped_tree_keeps_reference_order_and_hidden_leaves_without_name_copies() {
        let branches = [
            branch("a10", true, false),
            branch("a2", true, false),
            branch("master", true, true),
            branch("d", true, false),
            branch("e/x", true, false),
            branch("e/sub/ї", true, false),
            branch("origin/master", false, false),
        ];
        let mut favorites = Favorites::default();
        favorites.toggle(&branches[3]).unwrap();
        let expanded = BTreeSet::from(["refs/heads/e".into(), "refs/heads/e/sub".into()]);
        let model = Model::build_tree(
            &branches,
            &Options {
                query: "",
                preferences: &Preferences::default(),
                favorites: &favorites,
                local: true,
                remote: false,
                recent_open: true,
                tags_open: false,
                recent: &[],
                previous: None,
                expanded: &expanded,
            },
        );
        let names: Vec<_> = model
            .keys
            .iter()
            .filter_map(|key| match key {
                Key::Branch { index, .. } => Some(branches[*index].name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            names,
            [
                "master",
                "d",
                "e/sub/ї",
                "e/x",
                "a2",
                "a10",
                "origin/master"
            ]
        );
        assert!(model.rows.iter().any(|row| matches!(row, Row::Branch { index: 5, depth: 3, start, .. } if &branches[5].name[*start..] == "ї")));
        assert_eq!(
            model.keys.last(),
            Some(&Key::Branch {
                index: 6,
                row: usize::MAX
            })
        );
        assert_eq!(
            folder_reference(&branches[5], "e/sub".len()),
            "refs/heads/e/sub"
        );
        let collapsed = Model::build_tree(
            &branches,
            &Options {
                query: "",
                preferences: &Preferences::default(),
                favorites: &favorites,
                local: true,
                remote: false,
                recent_open: true,
                tags_open: false,
                recent: &[],
                previous: None,
                expanded: &BTreeSet::new(),
            },
        );
        assert_eq!(
            model
                .keys
                .iter()
                .filter(|key| matches!(key, Key::Branch { .. }))
                .count(),
            collapsed
                .keys
                .iter()
                .filter(|key| matches!(key, Key::Branch { .. }))
                .count()
        );
        assert!(collapsed.keys.contains(&Key::Branch {
            index: 5,
            row: usize::MAX
        }));
    }

    #[test]
    fn grouped_unicode_paths_and_identical_local_remote_prefixes_stay_distinct() {
        let branches = [
            branch("origin/Фіча/Їжак", true, true),
            branch("origin/Фіча/Їжак", false, false),
        ];
        let expanded =
            BTreeSet::from(["refs/heads/origin".into(), "refs/heads/origin/Фіча".into()]);
        let model = Model::build_tree(
            &branches,
            &Options {
                query: "ї",
                preferences: &Preferences::default(),
                favorites: &Favorites::default(),
                local: true,
                remote: true,
                recent_open: true,
                tags_open: false,
                recent: &[],
                previous: None,
                expanded: &expanded,
            },
        );
        assert!(model.rows.iter().any(|row| matches!(row, Row::Branch { index: 0, start, depth: 3, .. } if &branches[0].name[*start..] == "Їжак")));
        assert!(model.keys.contains(&Key::Branch {
            index: 1,
            row: usize::MAX
        }));
        assert!(model.rows.iter().any(|row| matches!(
            row,
            Row::Folder {
                index: 1,
                expanded: false,
                ..
            }
        )));
    }

    #[test]
    fn branch_natural_order_uses_reference_punctuation_and_numeric_rules() {
        let branches: Vec<_> = ["a_1", "a10", "a2", "Bb", "b", "a-1"]
            .into_iter()
            .map(|name| branch(name, true, false))
            .collect();
        let model = Model::build(&branches, "", true, true, false);
        let names: Vec<_> = model
            .keys
            .iter()
            .filter_map(|key| match key {
                Key::Branch { index, .. } => Some(branches[*index].name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["a-1", "a2", "a10", "a_1", "b", "Bb"]);
    }

    #[test]
    fn collapsed_large_group_keeps_small_paint_rows_and_complete_keyboard_indices() {
        let branches: Vec<_> = (0..10_000)
            .map(|i| branch(&format!("feature/{i:05}"), true, i == 9999))
            .collect();
        let model = Model::build_tree(
            &branches,
            &Options {
                query: "",
                preferences: &Preferences::default(),
                favorites: &Favorites::default(),
                local: true,
                remote: false,
                recent_open: true,
                tags_open: false,
                recent: &[],
                previous: None,
                expanded: &BTreeSet::new(),
            },
        );
        assert_eq!(model.rows.len(), 2);
        assert_eq!(model.keys.len(), 10_006);
        assert_eq!(
            model.keys[model.preferred],
            Key::Branch {
                index: 9999,
                row: usize::MAX
            }
        );
    }
}
