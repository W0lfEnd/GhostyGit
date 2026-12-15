use crate::persistence::write_json_atomic;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const LIMIT: usize = 256 * 1024;
const VERSION: u8 = 1;
pub const FIRST_IMAGE_TAB: u64 = u64::MAX - 2;
const TAB_LIMIT: usize = 32;
pub const GROUP_LIMIT: usize = 24;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Source {
    Working(PathBuf),
    Revision {
        path: PathBuf,
        revision: String,
        entry: crate::revision_browser::Entry,
    },
}

impl Source {
    pub fn path(&self) -> &Path {
        match self {
            Self::Working(path) | Self::Revision { path, .. } => path,
        }
    }

    fn valid(&self) -> bool {
        let path = self.path();
        relative_file(path)
            && match self {
                Self::Working(_) => true,
                Self::Revision {
                    revision, entry, ..
                } => valid_oid(revision) && valid_oid(&entry.oid),
            }
    }
}

fn relative_file(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn valid_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct View {
    pub start: usize,
    pub end: usize,
    pub caret: usize,
    pub anchor: usize,
    pub scroll: [f32; 2],
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Tab {
    pub id: u64,
    pub pinned: bool,
    pub view: View,
    #[serde(default)]
    pub markdown: u8,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Group {
    pub tabs: Vec<Tab>,
    pub selected: u64,
    pub scroll: f32,
    pub window: Option<[f32; 4]>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub enum Tree {
    #[default]
    Primary,
    Group(u64),
    Split {
        id: u64,
        down: bool,
        fraction: f32,
        first: Box<Tree>,
        second: Box<Tree>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DetachedWindow {
    pub bounds: [f32; 4],
    pub tree: Tree,
    pub active: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Layout {
    pub primary: Group,
    pub groups: BTreeMap<u64, Group>,
    pub tree: Tree,
    pub files: BTreeMap<u64, Source>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_tabs: Vec<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<u64, PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub windows: BTreeMap<u64, DetachedWindow>,
}

impl Layout {
    fn valid(&self) -> bool {
        fn window_bounds(rect: [f32; 4]) -> bool {
            rect.into_iter().all(f32::is_finite) && rect[2] > 0. && rect[3] > 0.
        }

        fn tree(
            node: &Tree,
            depth: usize,
            layout: &Layout,
            primary: &mut usize,
            used: &mut HashSet<u64>,
        ) -> bool {
            if depth > 24 {
                return false;
            }
            match node {
                Tree::Primary => {
                    *primary += 1;
                    *primary == 1
                }
                Tree::Group(group) => {
                    layout
                        .groups
                        .get(group)
                        .is_some_and(|pane| pane.window.is_none())
                        && used.insert(*group)
                }
                Tree::Split {
                    id,
                    fraction,
                    first,
                    second,
                    ..
                } => {
                    (1..u64::MAX / 2).contains(id)
                        && (0.15..=0.85).contains(fraction)
                        && tree(first, depth + 1, layout, primary, used)
                        && tree(second, depth + 1, layout, primary, used)
                }
            }
        }

        if self.files.len() > TAB_LIMIT
            || self.images.len() > TAB_LIMIT
            || self.recent_tabs.len() > self.files.len() + self.images.len()
            || self.recent_tabs.iter().enumerate().any(|(index, id)| {
                !(self.files.contains_key(id) || self.images.contains_key(id))
                    || self.recent_tabs[..index].contains(id)
            })
            || self.images.iter().any(|(&id, path)| {
                !(u64::MAX / 2 + 1..=FIRST_IMAGE_TAB).contains(&id)
                    || !relative_file(path)
                    || !crate::image_diff::supports(path)
                    || !self.primary.tabs.iter().any(|tab| tab.id == id)
            })
            || self.groups.len() > GROUP_LIMIT
            || self.windows.len() > self.groups.len()
            || self.primary.window.is_some()
            || self
                .files
                .iter()
                .any(|(id, file)| !(1..u64::MAX / 2).contains(id) || !file.valid())
        {
            return false;
        }
        let mut primary = 0;
        let mut docked = HashSet::new();
        if !tree(&self.tree, 0, self, &mut primary, &mut docked) || primary != 1 {
            return false;
        }
        for (&id, window) in &self.windows {
            let mut panes = HashSet::new();
            if !(1..u64::MAX / 2).contains(&id)
                || !window_bounds(window.bounds)
                || !tree(&window.tree, 0, self, &mut primary, &mut panes)
                || !panes.contains(&window.active)
                || panes.into_iter().any(|group| !docked.insert(group))
            {
                return false;
            }
        }
        self.groups.iter().all(|(id, group)| {
            (1..u64::MAX / 2).contains(id)
                && !group.tabs.is_empty()
                && match group.window {
                    Some(rect) => !self.windows.contains_key(id) && window_bounds(rect),
                    None => docked.contains(id),
                }
        }) && std::iter::once((&self.primary, true))
            .chain(self.groups.values().map(|group| (group, false)))
            .all(|(group, primary)| {
                let mut ids = HashSet::new();
                let limit = if primary {
                    TAB_LIMIT * 2 + 1
                } else {
                    TAB_LIMIT
                };
                group.tabs.len() <= limit
                    && group.tabs.iter().all(|tab| {
                        ids.insert(tab.id)
                            && (self.files.contains_key(&tab.id)
                                || primary && (tab.id == 0 || self.images.contains_key(&tab.id)))
                    })
                    && (ids.contains(&group.selected) || primary && group.selected == 0)
            })
    }
}

#[derive(Serialize, Deserialize)]
struct OnDisk {
    version: u8,
    project: String,
    layout: Layout,
}

fn location(project: &Path) -> Option<PathBuf> {
    Some(crate::settings::PushPreferences::location(project)?.with_extension("editors.json"))
}

pub fn load(project: &Path) -> Option<Layout> {
    let mut bytes = Vec::new();
    File::open(location(project)?)
        .ok()?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > LIMIT {
        return None;
    }
    let disk: OnDisk = serde_json::from_slice(&bytes).ok()?;
    (disk.version == VERSION
        && disk.project == crate::settings::project_key(project)
        && disk.layout.valid())
    .then_some(disk.layout)
}

pub fn save(project: &Path, layout: Layout) -> io::Result<()> {
    let Some(path) = location(project) else {
        return Ok(());
    };
    if !path.exists() && layout.files.is_empty() && layout.images.is_empty() {
        return Ok(());
    }
    if !layout.valid() {
        return Err(io::Error::other("The editor layout exceeds its limits."));
    }
    write_json_atomic(
        &path,
        &OnDisk {
            version: VERSION,
            project: crate::settings::project_key(project),
            layout,
        },
        LIMIT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_layout_keeps_split_panes_separate_from_the_main_window() {
        let mut layout = Layout::default();
        layout
            .files
            .insert(1, Source::Working("src/main.rs".into()));
        layout.recent_tabs.push(1);
        for group in [2, 3] {
            layout.groups.insert(
                group,
                Group {
                    tabs: vec![Tab {
                        id: 1,
                        pinned: false,
                        view: View::default(),
                        markdown: 0,
                    }],
                    selected: 1,
                    ..Group::default()
                },
            );
        }
        layout.windows.insert(
            2,
            DetachedWindow {
                bounds: [20., 40., 800., 600.],
                active: 3,
                tree: Tree::Split {
                    id: 3,
                    down: true,
                    fraction: 0.6,
                    first: Box::new(Tree::Group(2)),
                    second: Box::new(Tree::Group(3)),
                },
            },
        );
        let mut restored: Layout =
            serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.recent_tabs, [1]);
        restored.recent_tabs.push(1);
        assert!(!restored.valid());
        restored.recent_tabs.pop();
        restored.windows.get_mut(&2).unwrap().active = 1;
        assert!(!restored.valid());
        restored.windows.get_mut(&2).unwrap().active = 3;
        restored.windows.insert(
            6,
            DetachedWindow {
                bounds: [20., 40., 800., 600.],
                active: 3,
                tree: Tree::Group(3),
            },
        );
        assert!(!restored.valid());
    }

    #[test]
    fn worktree_images_remain_outside_the_text_and_diff_tab_id_ranges() {
        let mut layout = Layout::default();
        layout
            .images
            .insert(FIRST_IMAGE_TAB, "assets/logo.png".into());
        layout.primary.tabs.push(Tab {
            id: FIRST_IMAGE_TAB,
            pinned: true,
            view: View::default(),
            markdown: 0,
        });
        layout.primary.selected = FIRST_IMAGE_TAB;
        let mut restored: Layout =
            serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
        assert!(restored.valid());
        assert!(restored.primary.tabs[0].pinned);
        assert_eq!(
            restored.images[&FIRST_IMAGE_TAB],
            Path::new("assets/logo.png")
        );

        for id in [1, FIRST_IMAGE_TAB + 1, FIRST_IMAGE_TAB + 2] {
            restored.images.clear();
            restored.images.insert(id, "assets/logo.png".into());
            restored.primary.tabs[0].id = id;
            restored.primary.selected = id;
            assert!(!restored.valid(), "reserved tab ID: {id}");
        }
    }

    #[test]
    fn rejects_a_floating_group_referenced_by_the_docked_tree() {
        let mut layout = Layout::default();
        layout
            .files
            .insert(4, Source::Working("src/main.rs".into()));
        layout.groups.insert(
            2,
            Group {
                tabs: vec![Tab {
                    id: 4,
                    pinned: true,
                    view: View::default(),
                    markdown: 0,
                }],
                selected: 4,
                window: Some([20., 40., 800., 600.]),
                ..Default::default()
            },
        );
        assert!(layout.valid());
        let encoded = serde_json::to_vec(&layout).unwrap();
        let mut restored: Layout = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.valid());
        restored.tree = Tree::Split {
            id: 2,
            down: false,
            fraction: 0.6,
            first: Box::new(Tree::Primary),
            second: Box::new(Tree::Group(2)),
        };
        assert!(!restored.valid());
        restored.groups.get_mut(&2).unwrap().window = None;
        assert!(restored.valid());
        restored
            .files
            .insert(4, Source::Working("../outside".into()));
        assert!(!restored.valid());
    }
}
