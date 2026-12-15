use super::*;
use crate::scrollbar::ListScrollbar;
use rustgit_client::branch_expansion::Expansion;
use rustgit_client::branch_menu::{
    ACTIONS, Group as BranchGroup, Key as BranchKey, Model as BranchModel,
    Options as BranchOptions, Preferences as BranchPreferences, Row as BranchRow, folder_key,
    folder_reference,
};
use rustgit_client::favorites::Favorites;
use rustgit_client::navigation::{Branch, Directory, RecentProject, Tracking, same_path};
use rustgit_client::persistence::{Pending, Stored};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

actions!(
    navigation,
    [
        Repositories,
        Branches,
        Project,
        MenuNext,
        MenuPrevious,
        MenuAccept,
        MenuLeft,
        MenuRight,
        MenuCancel,
        MenuDeleteBranch,
        MenuFind,
        MenuPageNext,
        MenuPagePrevious,
        MenuFirst,
        MenuLast,
        FormAccept,
        FormNext,
        FormPrevious,
        NewBranchMenu
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("alt-1", Project, None),
        KeyBinding::new("ctrl-alt-n", NewBranchMenu, None),
        KeyBinding::new("down", MenuNext, Some("NavigationMenu")),
        KeyBinding::new("up", MenuPrevious, Some("NavigationMenu")),
        KeyBinding::new("enter", MenuAccept, Some("NavigationMenu")),
        KeyBinding::new("right", MenuRight, Some("NavigationMenu && !Editor")),
        KeyBinding::new("left", MenuLeft, Some("NavigationMenu && !Editor")),
        KeyBinding::new("escape", MenuCancel, Some("NavigationMenu")),
        KeyBinding::new(
            "delete",
            MenuDeleteBranch,
            Some("NavigationMenu && !Editor"),
        ),
        KeyBinding::new("ctrl-f", MenuFind, Some("NavigationMenu")),
        KeyBinding::new("pagedown", MenuPageNext, Some("NavigationMenu")),
        KeyBinding::new("pageup", MenuPagePrevious, Some("NavigationMenu")),
        KeyBinding::new("home", MenuFirst, Some("NavigationMenu && !Editor")),
        KeyBinding::new("end", MenuLast, Some("NavigationMenu && !Editor")),
        KeyBinding::new("ctrl-home", MenuFirst, Some("NavigationMenu")),
        KeyBinding::new("ctrl-end", MenuLast, Some("NavigationMenu")),
        KeyBinding::new(
            "enter",
            FormAccept,
            Some("NavigationForm && !NavigationFormControl"),
        ),
        KeyBinding::new("tab", FormNext, Some("NavigationForm")),
        KeyBinding::new("shift-tab", FormPrevious, Some("NavigationForm")),
    ]);
}

#[derive(Clone, Copy)]
enum Form {
    Branch,
    Rename,
    Revision,
    Worktree,
    Clone,
    Tag,
}
#[derive(Clone)]
struct ProjectRow {
    expandable: bool,
    path: Arc<Path>,
    depth: usize,
    directory: bool,
    more: bool,
}

struct ProjectDirectory {
    entries: Vec<ProjectEntry>,
    more: bool,
}

struct ProjectEntry {
    path: Arc<Path>,
    directory: bool,
    expandable: bool,
}

impl ProjectDirectory {
    fn allocated_bytes(&self) -> usize {
        self.entries.capacity() * size_of::<ProjectEntry>()
            + self
                .entries
                .iter()
                .map(|entry| {
                    // The path allocation includes the two Arc reference counters.
                    entry
                        .path
                        .as_os_str()
                        .len()
                        .next_multiple_of(size_of::<usize>())
                        + 2 * size_of::<usize>()
                })
                .sum::<usize>()
    }
}

struct BranchNode {
    group: BranchGroup,
    reference: Option<SharedString>,
}

enum BranchSelection {
    Action(usize),
    Branch(SharedString, BranchGroup),
    Node(BranchNode),
}

const UPDATE_BRANCH_ACTION: usize = 7;

fn tracking_indicators(tracking: Tracking, counts: bool) -> impl Iterator<Item = Div> {
    [
        ("pull", tracking.behind, 0x548af7),
        ("push", tracking.ahead, 0x57965c),
    ]
    .into_iter()
    .filter(|&(_, count, _)| count > 0)
    .map(move |(arrow, count, color)| {
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .child(colored_icon(arrow, color).size(px(12.)))
            .when(counts, |view| {
                view.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(color))
                        .child(if count > 99 {
                            "99+".into()
                        } else {
                            count.to_string()
                        }),
                )
            })
    })
}

pub(super) struct Navigation {
    branches: Vec<Branch>,
    has_remotes: bool,
    recent_branches: Vec<usize>,
    previous_branch: Option<usize>,
    current_tag: Option<String>,
    recent: Vec<RecentProject>,
    search: Entity<Editor>,
    last_query: String,
    branch_model: BranchModel,
    branch_scroll: UniformListScrollHandle,
    repository_scroll: ScrollHandle,
    error_scroll: ScrollHandle,
    preferences: Arc<BranchPreferences>,
    favorites: Arc<Favorites>,
    expansion: Arc<Expansion>,
    preferences_io: Arc<Pending<BranchPreferences>>,
    favorites_io: Arc<Pending<Favorites>>,
    expansion_io: Arc<Pending<Expansion>>,
    preferences_task: Option<Task<()>>,
    favorites_task: Option<Task<()>>,
    expansion_task: Option<Task<()>>,
    menu_loaded: bool,
    branch_folders: BTreeSet<String>,
    group_cursor: Option<(usize, usize)>,
    group_row: Option<usize>,
    settings_open: bool,
    settings_selection: Option<BranchSelection>,
    selection_changed: bool,
    tree_keyboard: bool,
    viewport_height: Pixels,
    resize_origin: Point<Pixels>,
    menu_focus: FocusHandle,
    submenu_focus: FocusHandle,
    repository_anchor: Point<Pixels>,
    repository_mouse_position: Option<Point<Pixels>>,
    branch_anchor: Point<Pixels>,
    viewport_width: Pixels,
    submenu_y: Pixels,
    cursor: usize,
    branch_actions: Option<usize>,
    branch_actions_group: Option<BranchGroup>,
    local_open: bool,
    remote_open: bool,
    recent_open: bool,
    tags_open: bool,
    form: Form,
    form_base: Option<String>,
    rename_branch: Option<Branch>,
    first: Entity<Editor>,
    second: Entity<Editor>,
    checkout: bool,
    checkout_focus: FocusHandle,
    cancel_focus: FocusHandle,
    submit_focus: FocusHandle,
    pub(super) form_pending: bool,
    pub(super) form_error: Option<String>,
    pub(super) restore_focus: bool,
    message_height_before_project: f32,
    pub(super) project_open: bool,
    pub(super) project_height: f32,
    pub(super) project_focus: FocusHandle,
    directories: BTreeMap<PathBuf, ProjectDirectory>,
    expanded: BTreeSet<PathBuf>,
    project_rows: Vec<ProjectRow>,
    project_anchor: Option<(Arc<Path>, bool)>,
    project_selected: usize,
    project_scroll: UniformListScrollHandle,
    directory_loading: bool,
    directory_queue: VecDeque<(PathBuf, usize)>,
    pub(super) preview: Option<Entity<Editor>>,
    pub(super) preview_path: Option<PathBuf>,
}

impl Navigation {
    pub(super) fn log_branches(&self) -> &[Branch] {
        &self.branches
    }
    pub(super) fn preferences(&self) -> Option<BranchPreferences> {
        self.menu_loaded.then_some(*self.preferences)
    }
    pub(super) fn new(cx: &mut Context<Client>) -> Self {
        let search = cx.new(|cx| Editor::new("Search for branches and actions", false, cx));
        cx.observe(&search, |client, _, cx| {
            client.nav.search.update(cx, |editor, cx| {
                editor.transform_text(|text| text.trim_end().to_owned(), cx)
            });
            let query = client.nav.search.read(cx).text_owned();
            if client.nav.last_query != query {
                if client.watch_diagnostics {
                    rustgit_client::diagnostic!(
                        "TREE_SEARCH query={query:?} field={}",
                        !client.nav.tree_keyboard
                    );
                }
                client.nav.last_query = query;
                if client.popup == Some(Popup::Branches) {
                    client.rebuild_branch_menu(cx);
                    client.nav.branch_actions = None;
                    client.record_branch_expansion(cx);
                    cx.notify();
                }
            }
        })
        .detach();
        let first = cx.new(|cx| Editor::new("", false, cx));
        let second = cx.new(|cx| Editor::new("", false, cx));
        cx.observe(&first, |this, editor, cx| {
            if this.popup == Some(Popup::NavigationForm) && matches!(this.nav.form, Form::Rename) {
                editor.update(cx, |editor, cx| {
                    editor.transform_text(rustgit_client::push::clean_branch_name, cx)
                });
                this.nav.form_error = None;
            }
            cx.notify();
        })
        .detach();
        cx.observe(&second, |_, _, cx| cx.notify()).detach();
        let preferences = Arc::new(BranchPreferences::default());
        let favorites = Arc::new(Favorites::default());
        let expansion = Arc::new(Expansion::default());
        Self {
            preferences_io: Arc::new(Pending::new(preferences.clone())),
            favorites_io: Arc::new(Pending::new(favorites.clone())),
            expansion_io: Arc::new(Pending::new(expansion.clone())),
            preferences_task: None,
            favorites_task: None,
            expansion_task: None,
            menu_loaded: false,
            expansion,
            branches: Vec::new(),
            has_remotes: false,
            recent_branches: Vec::new(),
            previous_branch: None,
            current_tag: None,
            recent: Vec::new(),
            search,
            last_query: String::new(),
            branch_model: BranchModel::default(),
            branch_scroll: UniformListScrollHandle::new(),
            repository_scroll: ScrollHandle::new(),
            error_scroll: ScrollHandle::new(),
            preferences,
            favorites,
            branch_folders: BTreeSet::new(),
            group_cursor: None,
            group_row: None,
            settings_open: false,
            settings_selection: None,
            selection_changed: false,
            tree_keyboard: true,
            viewport_height: px(1000.),
            resize_origin: point(px(0.), px(0.)),
            menu_focus: cx.focus_handle(),
            submenu_focus: cx.focus_handle(),
            repository_anchor: point(px(103.), px(40.)),
            repository_mouse_position: None,
            branch_anchor: point(px(330.), px(40.)),
            viewport_width: px(1583.),
            submenu_y: px(240.),
            cursor: 0,
            branch_actions: None,
            branch_actions_group: None,
            local_open: true,
            remote_open: false,
            recent_open: true,
            tags_open: false,
            form: Form::Branch,
            form_base: None,
            rename_branch: None,
            first,
            second,
            checkout: true,
            checkout_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            submit_focus: cx.focus_handle(),
            form_pending: false,
            form_error: None,
            restore_focus: false,
            message_height_before_project: 322.,
            project_open: false,
            project_height: 400.,
            project_focus: cx.focus_handle(),
            directories: BTreeMap::new(),
            expanded: BTreeSet::new(),
            project_rows: Vec::new(),
            project_anchor: None,
            project_selected: 0,
            project_scroll: UniformListScrollHandle::new(),
            directory_loading: false,
            directory_queue: VecDeque::new(),
            preview: None,
            preview_path: None,
        }
    }
    pub(super) fn repository_changed(&mut self) {
        self.branches.clear();
        self.has_remotes = false;
        self.recent_branches.clear();
        self.previous_branch = None;
        self.current_tag = None;
        self.branch_model = BranchModel::default();
        self.preferences_task.take();
        self.favorites_task.take();
        self.expansion_task.take();
        self.preferences = Arc::new(BranchPreferences::default());
        self.favorites = Arc::new(Favorites::default());
        self.expansion = Arc::new(Expansion::default());
        self.preferences_io = Arc::new(Pending::new(self.preferences.clone()));
        self.favorites_io = Arc::new(Pending::new(self.favorites.clone()));
        self.expansion_io = Arc::new(Pending::new(self.expansion.clone()));
        self.menu_loaded = false;
        self.branch_folders.clear();
        self.group_cursor = None;
        self.group_row = None;
        self.settings_open = false;
        self.settings_selection = None;
        self.selection_changed = false;
        self.directories.clear();
        self.expanded.clear();
        self.expanded.insert(PathBuf::new());
        self.project_rows = Vec::new();
        self.project_anchor = None;
        self.project_selected = 0;
        self.directory_loading = false;
        self.directory_queue.clear();
        self.preview = None;
        self.preview_path = None;
    }

    pub(super) fn repository_opened(&mut self) {
        self.menu_loaded = false;
    }
}

impl Client {
    fn branch_selection(&self) -> Option<BranchSelection> {
        if let Some(index) = self.nav.branch_actions
            && let Some(branch) = self.nav.branches.get(index)
        {
            return Some(BranchSelection::Branch(
                branch.reference.clone().into(),
                self.nav.branch_actions_group?,
            ));
        }
        if let Some(node) = self.nav.group_row.and_then(|row| self.branch_node(row)) {
            return Some(BranchSelection::Node(node));
        }
        match self.nav.branch_model.keys.get(self.nav.cursor)? {
            BranchKey::Action(index) => Some(BranchSelection::Action(*index)),
            BranchKey::Branch { index, .. } => Some(BranchSelection::Branch(
                self.nav.branches[*index].reference.clone().into(),
                self.nav.branch_model.key_group(self.nav.cursor)?,
            )),
            BranchKey::Node { row } => self.branch_node(*row).map(BranchSelection::Node),
        }
    }

    fn restore_branch_selection(&mut self, selection: BranchSelection, cx: &mut Context<Self>) {
        let cursor = match selection {
            BranchSelection::Action(index) => self.nav.branch_model.action_cursor(index),
            BranchSelection::Branch(reference, group) => self
                .nav
                .branches
                .iter()
                .position(|branch| branch.reference == reference.as_ref())
                .and_then(|index| self.branch_key_cursor(index, Some(group))),
            BranchSelection::Node(node) => {
                if let Some(row) = self.branch_node_position(&node) {
                    self.select_branch_node(row, cx);
                }
                return;
            }
        };
        if let Some(cursor) = cursor {
            self.nav.cursor = cursor;
            self.nav.selection_changed = true;
            self.scroll_branch_selection(cx);
            self.report_branch_selection();
        }
    }
    fn navigation_tree_mode(&mut self, active: bool, cx: &mut Context<Self>) {
        let entered = active && !self.nav.tree_keyboard;
        self.nav.tree_keyboard = active;
        self.nav.search.update(cx, |editor, cx| {
            if entered {
                editor.caret_to_end(cx);
            }
            if editor.show_caret == active {
                editor.show_caret = !active;
                cx.notify();
            }
        });
    }

    fn branch_node(&self, position: usize) -> Option<BranchNode> {
        match self.nav.branch_model.rows.get(position)? {
            BranchRow::Group(group) => Some(BranchNode {
                group: *group,
                reference: None,
            }),
            BranchRow::Folder {
                index, end, group, ..
            } => Some(BranchNode {
                group: *group,
                reference: Some(
                    folder_reference(&self.nav.branches[*index], *end)
                        .to_owned()
                        .into(),
                ),
            }),
            _ => None,
        }
    }

    fn branch_node_position(&self, node: &BranchNode) -> Option<usize> {
        self.nav.branch_model.rows.iter().position(|row| match row {
            BranchRow::Group(group) => *group == node.group && node.reference.is_none(),
            BranchRow::Folder {
                index, end, group, ..
            } => {
                *group == node.group
                    && node.reference.as_ref().is_some_and(|reference| {
                        folder_reference(&self.nav.branches[*index], *end) == reference.as_ref()
                    })
            }
            _ => false,
        })
    }

    fn select_branch_node(&mut self, position: usize, cx: &mut Context<Self>) {
        let Some(node) = self.branch_node(position) else {
            return;
        };
        self.nav.group_row = Some(position);
        self.nav.cursor = self
            .nav
            .branch_model
            .keys
            .iter()
            .position(|key| *key == BranchKey::Node { row: position })
            .unwrap_or(usize::MAX);
        self.nav.group_cursor = if self.nav.search.read(cx).text().is_empty() {
            None
        } else {
            let matching = |cursor: usize, key: &BranchKey| matches!(key, BranchKey::Branch { index, .. } if self.nav.branch_model.key_group(cursor) == Some(node.group) && node.reference.as_ref().is_none_or(|reference| self.nav.branches[*index].reference.strip_prefix(reference.as_ref()).is_some_and(|suffix| suffix.starts_with('/'))));
            let keys = &self.nav.branch_model.keys;
            keys.iter()
                .enumerate()
                .position(|(cursor, key)| matching(cursor, key))
                .zip(
                    keys.iter()
                        .enumerate()
                        .rposition(|(cursor, key)| matching(cursor, key)),
                )
        };
        self.nav.selection_changed = true;
        self.nav
            .branch_scroll
            .scroll_to_item(position, ScrollStrategy::Center);
        self.report_branch_selection();
        cx.notify();
    }

    fn report_branch_selection(&self) {
        if !self.watch_diagnostics {
            return;
        }
        let key = self.nav.branch_model.keys.get(self.nav.cursor);
        let row = self
            .nav
            .group_row
            .and_then(|row| self.nav.branch_model.rows.get(row));
        let (value, group) = if let Some(row) = row {
            match row {
                BranchRow::Group(group) => (group.label(), Some(*group)),
                BranchRow::Folder {
                    index, end, group, ..
                } => (
                    folder_reference(&self.nav.branches[*index], *end),
                    Some(*group),
                ),
                _ => return,
            }
        } else {
            match key {
                Some(BranchKey::Action(index)) => (ACTIONS[*index].0, None),
                Some(BranchKey::Branch { index, .. }) => (
                    self.nav.branches[*index].reference.as_str(),
                    self.nav.branch_model.key_group(self.nav.cursor),
                ),
                _ => return,
            }
        };
        rustgit_client::diagnostic!("TREE_SELECTION value={value:?} group={group:?} key={key:?}");
    }

    fn branch_horizontal(&mut self, right: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup != Some(Popup::Branches) {
            return;
        }
        self.navigation_tree_mode(true, cx);
        if self.nav.settings_open || self.nav.branch_actions.is_some() {
            if !right {
                self.close_navigation_child(window, cx);
            }
            return;
        }
        let row = self
            .nav
            .group_row
            .or_else(|| self.nav.branch_model.row(self.nav.cursor));
        let Some(row) = row else { return };
        if let Some(node) = self.branch_node(row) {
            let expanded = match self.nav.branch_model.rows[row] {
                BranchRow::Group(_) => self.branch_group_open(node.group),
                BranchRow::Folder { expanded, .. } => expanded,
                _ => false,
            };
            if expanded == right {
                if right {
                    if let Some(child) = self.nav.branch_model.child(row) {
                        if self.branch_node(child).is_some() {
                            self.select_branch_node(child, cx);
                        } else if let BranchRow::Branch { cursor, .. } =
                            self.nav.branch_model.rows[child]
                        {
                            self.nav.cursor = cursor;
                            self.nav.group_row = None;
                            self.nav.group_cursor = None;
                            self.nav.selection_changed = true;
                            self.scroll_branch_selection(cx);
                            self.report_branch_selection();
                            cx.notify();
                        }
                    }
                    return;
                }
                if let Some(parent) = self.nav.branch_model.parent(row) {
                    self.select_branch_node(parent, cx);
                }
            } else {
                self.branch_group_click(row, cx);
            }
        } else if right {
            self.nav_menu_accept(window, cx);
        } else if let Some(parent) = self.nav.branch_model.parent(row) {
            self.select_branch_node(parent, cx);
        }
    }

    fn close_navigation_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.nav.branch_actions.take() {
            self.nav.cursor = self
                .branch_key_cursor(index, self.nav.branch_actions_group)
                .unwrap_or(self.nav.branch_model.preferred);
            self.scroll_branch_selection(cx);
        } else if self.nav.settings_open {
            self.nav.settings_open = false;
            self.rebuild_branch_menu(cx);
            if let Some(selection) = self.nav.settings_selection.take() {
                self.restore_branch_selection(selection, cx);
            }
        } else {
            self.popup = None;
            window.focus(&self.focus);
            cx.notify();
            return;
        }
        self.navigation_tree_mode(true, cx);
        window.focus(&self.nav.search.read(cx).focus);
        self.report_branch_selection();
        cx.notify();
    }

    fn nav_menu_boundary(&mut self, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup == Some(Popup::Branches) && !self.nav.tree_keyboard {
            if last {
                window.dispatch_action(Box::new(crate::input::DocumentEnd), cx);
            } else {
                window.dispatch_action(Box::new(crate::input::DocumentStart), cx);
            }
            return;
        }
        self.nav.group_cursor = None;
        self.nav.cursor = 0;
        self.nav_menu_move(if last { -1 } else { 0 }, cx);
    }
    pub(super) fn receive_navigation(
        &mut self,
        menu: rustgit_client::navigation::Menu,
        recent: Vec<RecentProject>,
        preferences: BranchPreferences,
        favorites: Favorites,
        expansion: Expansion,
        cx: &mut Context<Self>,
    ) {
        let selected_project = (self.popup == Some(Popup::Repositories))
            .then(|| {
                self.repository_paths()
                    .nth(self.nav.cursor.checked_sub(2)?)
                    .map(Path::to_owned)
            })
            .flatten();
        let submenu = self
            .nav
            .branch_actions
            .and_then(|index| self.nav.branches.get(index))
            .map(|branch| branch.reference.clone());
        let submenu_cursor = self.nav.cursor;
        let selected_group = self.nav.branch_model.key_group(self.nav.cursor);
        let selected_node = self.nav.group_row.and_then(|row| self.branch_node(row));
        let selected = if self.nav.selection_changed && self.nav.branch_actions.is_none() {
            self.nav
                .branch_model
                .keys
                .get(self.nav.cursor)
                .and_then(|key| match key {
                    BranchKey::Branch { index, .. } => self
                        .nav
                        .branches
                        .get(*index)
                        .map(|branch| branch.reference.clone()),
                    _ => None,
                })
        } else {
            None
        };
        let selected_action = self
            .nav
            .selection_changed
            .then(|| self.nav.branch_model.keys.get(self.nav.cursor).copied())
            .flatten();
        self.nav.branches = menu.references;
        self.nav.has_remotes = menu.has_remotes;
        self.nav.recent_branches = menu.recent;
        self.nav.previous_branch = menu.previous;
        self.nav.current_tag = menu.current_tag;
        self.nav.recent = recent;
        if let Some(path) = selected_project {
            self.nav.cursor = self.repository_row(&path).unwrap_or(2);
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "REPOSITORIES refreshed cursor={} selected={path:?}",
                    self.nav.cursor
                );
            }
        }
        if !self.nav.menu_loaded {
            self.nav.preferences = Arc::new(preferences);
            self.nav.favorites = Arc::new(favorites);
            self.nav.expansion = Arc::new(expansion);
            self.nav.preferences_io = Arc::new(Pending::new(self.nav.preferences.clone()));
            self.nav.favorites_io = Arc::new(Pending::new(self.nav.favorites.clone()));
            self.nav.expansion_io = Arc::new(Pending::new(self.nav.expansion.clone()));
            self.nav.menu_loaded = true;
            self.apply_branch_expansion();
        }
        if self.popup == Some(Popup::Branches) {
            self.rebuild_branch_menu(cx);
            if let Some(reference) = selected {
                if let Some(cursor) = self
                    .nav
                    .branches
                    .iter()
                    .position(|branch| branch.reference == reference)
                    .and_then(|index| self.branch_key_cursor(index, selected_group))
                {
                    self.nav.cursor = cursor;
                    self.nav.selection_changed = true;
                    self.scroll_branch_selection(cx);
                }
            } else if let Some(BranchKey::Action(action)) = selected_action
                && let Some(cursor) = self.nav.branch_model.action_cursor(action)
            {
                self.nav.cursor = cursor;
                self.nav.selection_changed = true;
            }
            if let Some(reference) = submenu {
                self.nav.branch_actions = self
                    .nav
                    .branches
                    .iter()
                    .position(|branch| branch.reference == reference);
                if self.nav.branch_actions.is_some() {
                    self.nav.cursor = submenu_cursor;
                } else {
                    self.popup = None;
                    self.nav.restore_focus = true;
                }
            }
            if self.nav.settings_open {
                self.nav.cursor = submenu_cursor.min(3);
            } else if self.nav.branch_actions.is_none()
                && let Some(node) = selected_node
                && let Some(position) = self.branch_node_position(&node)
            {
                self.select_branch_node(position, cx);
            }
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "NAVIGATION branches={} recent={:?}",
                self.nav
                    .branches
                    .iter()
                    .filter(|reference| !reference.tag)
                    .count(),
                self.nav
                    .recent
                    .iter()
                    .map(|project| &project.path)
                    .collect::<Vec<_>>()
            );
        }
        if self.popup == Some(Popup::Branches) {
            self.record_branch_expansion(cx);
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "REFERENCE_MENU tags={} recent_branches={:?} previous={:?}",
                self.nav
                    .branches
                    .iter()
                    .filter(|reference| reference.tag)
                    .count(),
                self.nav
                    .recent_branches
                    .iter()
                    .map(|index| &self.nav.branches[*index].name)
                    .collect::<Vec<_>>(),
                self.nav
                    .previous_branch
                    .map(|index| &self.nav.branches[index].name)
            );
        }
        self.status.clear();
        cx.notify();
    }

    fn open_navigation(&mut self, popup: Popup, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.popup == Some(popup) {
            self.popup = None;
            window.focus(&self.focus);
            cx.notify();
            return;
        }
        self.nav.branch_actions = None;
        self.nav.settings_open = false;
        self.nav.settings_selection = None;
        self.navigation_tree_mode(true, cx);
        if popup == Popup::Branches {
            self.apply_branch_expansion();
        }
        self.nav.search.update(cx, |editor, cx| editor.clear(cx));
        self.nav.cursor = if popup == Popup::Branches {
            4
        } else if self.repo.is_some() {
            2
        } else {
            0
        };
        self.popup = Some(popup);
        if popup == Popup::Repositories {
            self.nav.repository_mouse_position = Some(window.mouse_position());
        }
        if popup == Popup::Repositories && self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "REPOSITORIES open cursor={} choices={:?}",
                self.nav.cursor,
                self.repository_choices()
                    .map(|project| project.name)
                    .collect::<Vec<_>>()
            );
        }
        if popup == Popup::Branches {
            self.rebuild_branch_menu(cx);
            self.record_branch_expansion(cx);
        }
        window.focus(if popup == Popup::Branches {
            &self.nav.search.read(cx).focus
        } else {
            &self.nav.menu_focus
        });
        self.request(
            Request::Navigation(self.snapshot.branch.clone(), self.nav.preferences()),
            cx,
        );
        cx.notify();
    }

    pub(super) fn repository_widget(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = self
            .repo
            .as_ref()
            .map_or_else(|| "Open Repository".into(), Repository::name);
        div()
            .id("repository")
            .occlude()
            .relative()
            .h(px(30.))
            .px(px(7.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(5.))
            .hover(|view| view.bg(rgb(0x39464a)))
            .when(self.popup == Some(Popup::Repositories), |view| {
                view.bg(rgb(0x39464a))
            })
            .child(project_avatar(&name))
            .child(name)
            .child(icon("down"))
            .child(anchor_tracker(cx.weak_entity(), true))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_navigation(Popup::Repositories, window, cx)
            }))
    }

    pub(super) fn branch_widget(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tracking = self.snapshot.tracking;
        div()
            .id("branch-widget")
            .occlude()
            .relative()
            .h(px(30.))
            .px(px(7.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(5.))
            .hover(|view| view.bg(rgb(0x39464a)))
            .when(self.popup == Some(Popup::Branches), |view| {
                view.bg(rgb(0x39464a))
            })
            .child(icon("branch"))
            .child(if self.snapshot.branch.is_empty() {
                "HEAD".into()
            } else if self.snapshot.branch == "HEAD" {
                self.nav
                    .current_tag
                    .clone()
                    .unwrap_or_else(|| "HEAD".into())
            } else {
                self.snapshot.branch.clone()
            })
            .children(tracking_indicators(tracking, false))
            .child(icon("down"))
            .child(anchor_tracker(cx.weak_entity(), false))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(
                cx.listener(|this, _, window, cx| {
                    this.open_navigation(Popup::Branches, window, cx)
                }),
            )
    }

    pub(super) fn navigation_new_branch(
        &mut self,
        _: &NewBranchMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.nav.branch_actions = None;
        self.show_navigation_form(Form::Branch, window, cx);
    }

    pub(super) fn new_reference_at_commit(
        &mut self,
        id: String,
        tag: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.nav.branch_actions = None;
        self.show_navigation_form(if tag { Form::Tag } else { Form::Branch }, window, cx);
        self.nav.form_base = Some(id);
    }

    pub(super) fn clone_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_navigation_form(Form::Clone, window, cx);
    }

    fn show_navigation_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.nav.form = form;
        self.nav.rename_branch = if matches!(form, Form::Rename) {
            self.nav
                .branch_actions
                .and_then(|index| self.nav.branches.get(index))
                .filter(|branch| branch.local)
                .cloned()
        } else {
            None
        };
        self.nav.form_base = self
            .nav
            .branch_actions
            .and_then(|index| self.nav.branches.get(index))
            .map(|branch| branch.id.clone());
        let initial_name = self
            .nav
            .rename_branch
            .as_ref()
            .map_or_else(String::new, |branch| branch.name.clone());
        self.nav.first.update(cx, |editor, cx| {
            editor.set_text(initial_name, matches!(form, Form::Rename), cx)
        });
        self.nav
            .second
            .update(cx, |editor, cx| editor.set_text(String::new(), false, cx));
        self.nav.checkout = !matches!(form, Form::Rename);
        self.nav.form_error = None;
        self.popup = Some(Popup::NavigationForm);
        window.focus(&self.nav.first.read(cx).focus);
        cx.notify();
    }

    fn submit_navigation_form(
        &mut self,
        _: &FormAccept,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if self.nav.cancel_focus.is_focused(window) {
            self.popup = None;
            window.focus(&self.focus);
            cx.notify();
            return;
        }
        let first = self.nav.first.read(cx).text().trim().to_owned();
        let second = self.nav.second.read(cx).text().trim().to_owned();
        if first.is_empty()
            || matches!(self.nav.form, Form::Worktree | Form::Clone) && second.is_empty()
        {
            return;
        }
        let request = match self.nav.form {
            Form::Branch => {
                Request::NewBranch(first, self.nav.checkout, self.nav.form_base.clone())
            }
            Form::Rename => {
                if let Some(error) = self.rename_validation(cx) {
                    self.nav.form_error = Some(error);
                    cx.notify();
                    return;
                }
                let Some(branch) = self.nav.rename_branch.clone() else {
                    return;
                };
                Request::RenameBranch(branch, first, self.nav.checkout)
            }
            Form::Tag => {
                Request::NewCommitTag(first, self.nav.form_base.clone().unwrap_or_default())
            }
            Form::Revision => Request::CheckoutRevision(first),
            Form::Worktree => Request::NewWorktree(PathBuf::from(second), first),
            Form::Clone => Request::CloneRepository(first, PathBuf::from(second)),
        };
        self.nav.form_pending = true;
        self.nav.form_error = None;
        self.request(request, cx);
    }

    fn navigation_form_focus(&self, delta: isize, window: &mut Window, cx: &App) {
        let mut controls = vec![self.nav.first.read(cx).focus.clone()];
        if matches!(self.nav.form, Form::Worktree | Form::Clone) {
            controls.push(self.nav.second.read(cx).focus.clone());
        }
        if matches!(self.nav.form, Form::Branch) || self.rename_has_upstream() {
            controls.push(self.nav.checkout_focus.clone());
        }
        controls.push(self.nav.submit_focus.clone());
        controls.push(self.nav.cancel_focus.clone());
        let current = controls
            .iter()
            .position(|focus| focus.is_focused(window))
            .unwrap_or(0);
        let next = (current as isize + delta).rem_euclid(controls.len() as isize) as usize;
        window.focus(&controls[next]);
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "NAVFORM focus current={current} next={next} count={}",
                controls.len()
            );
        }
    }

    pub(super) fn navigation_form_finished(&mut self, error: Option<String>) {
        if self.nav.form_pending {
            self.nav.form_pending = false;
            if error.is_none() && self.popup == Some(Popup::NavigationForm) {
                self.popup = None;
                self.nav.restore_focus = true;
            }
            self.nav.form_error = error;
        }
    }

    fn rename_has_upstream(&self) -> bool {
        matches!(self.nav.form, Form::Rename)
            && self
                .nav
                .rename_branch
                .as_ref()
                .is_some_and(|branch| !branch.upstream.is_empty())
    }

    fn rename_validation(&self, cx: &App) -> Option<String> {
        let name_text = self.nav.first.read(cx).snapshot();
        let name = name_text.trim();
        if !rustgit_client::push::valid_ref_name(name) {
            Some("Enter a valid branch name.".into())
        } else if self.nav.branches.iter().any(|branch| {
            branch.local
                && (branch.name == name
                    || name
                        .strip_prefix(&branch.name)
                        .is_some_and(|suffix| suffix.starts_with('/'))
                    || branch
                        .name
                        .strip_prefix(name)
                        .is_some_and(|suffix| suffix.starts_with('/')))
        }) {
            Some(format!("A local branch conflicts with {name}."))
        } else {
            None
        }
    }

    fn build_branch_model(&mut self, cx: &App) {
        self.nav.branch_model = BranchModel::build_tree(
            &self.nav.branches,
            &BranchOptions {
                query: &self.nav.search.read(cx).text(),
                preferences: &self.nav.preferences,
                favorites: &self.nav.favorites,
                local: self.nav.local_open,
                remote: self.nav.remote_open,
                recent_open: self.nav.recent_open,
                tags_open: self.nav.tags_open,
                recent: &self.nav.recent_branches,
                previous: self.nav.previous_branch,
                expanded: &self.nav.branch_folders,
            },
        );
    }

    fn rebuild_branch_menu(&mut self, cx: &App) {
        self.nav.selection_changed = false;
        self.nav.group_cursor = None;
        self.nav.group_row = None;
        self.build_branch_model(cx);
        self.nav.cursor = self.nav.branch_model.preferred;
        self.scroll_branch_selection(cx);
        self.report_branch_selection();
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "BRANCH_MENU filter_actions={} actions={:?} rows={} keys={} grouped={}",
                self.nav.preferences.filter_actions,
                self.nav.branch_model.actions,
                self.nav.branch_model.rows.len(),
                self.nav.branch_model.keys.len(),
                self.nav.preferences.group_by_directory
            );
        }
    }

    fn scroll_branch_selection(&mut self, cx: &App) {
        self.nav.group_row = match self.nav.branch_model.keys.get(self.nav.cursor) {
            Some(BranchKey::Node { row }) => Some(*row),
            _ => None,
        };
        if let Some(BranchKey::Branch { index, row }) =
            self.nav.branch_model.keys.get(self.nav.cursor).copied()
        {
            if row == usize::MAX {
                let branch = &self.nav.branches[index];
                let group = self
                    .nav
                    .branch_model
                    .key_group(self.nav.cursor)
                    .unwrap_or(BranchGroup::Local);
                match group {
                    BranchGroup::Recent => self.nav.recent_open = true,
                    BranchGroup::Local => self.nav.local_open = true,
                    BranchGroup::Remote => self.nav.remote_open = true,
                    BranchGroup::Tags => self.nav.tags_open = true,
                }
                if self.nav.preferences.group_by_directory {
                    let mut bytes = self
                        .nav
                        .branch_folders
                        .iter()
                        .map(String::len)
                        .sum::<usize>();
                    for (end, ch) in branch.name.char_indices() {
                        if ch == '/' {
                            let prefix = folder_key(branch, end, group);
                            if !self.nav.branch_folders.contains(prefix.as_ref()) {
                                if self.nav.branch_folders.len() >= 4096
                                    || bytes + prefix.len() > 512 * 1024
                                {
                                    break;
                                }
                                bytes += prefix.len();
                                self.nav.branch_folders.insert(prefix.into_owned());
                            }
                        }
                    }
                }
                self.build_branch_model(cx);
                self.nav.cursor = self
                    .branch_key_cursor(index, Some(group))
                    .unwrap_or(self.nav.branch_model.preferred);
            }
            if let Some(BranchKey::Branch { row, .. }) =
                self.nav.branch_model.keys.get(self.nav.cursor)
                && *row != usize::MAX
            {
                self.nav
                    .branch_scroll
                    .scroll_to_item(*row, ScrollStrategy::Center);
            }
        }
        if let Some(row) = self.nav.branch_model.row(self.nav.cursor) {
            self.nav
                .branch_scroll
                .scroll_to_item(row, ScrollStrategy::Center);
        }
    }

    fn branch_group_open(&self, group: BranchGroup) -> bool {
        match group {
            BranchGroup::Recent => self.nav.recent_open,
            BranchGroup::Local => self.nav.local_open,
            BranchGroup::Remote => self.nav.remote_open,
            BranchGroup::Tags => self.nav.tags_open,
        }
    }

    fn branch_key_cursor(&self, index: usize, group: Option<BranchGroup>) -> Option<usize> {
        self.nav.branch_model.keys.iter().enumerate().position(|(cursor, key)| matches!(key, BranchKey::Branch { index: candidate, .. } if *candidate == index) && self.nav.branch_model.key_group(cursor) == group)
            .or_else(|| self.nav.branch_model.keys.iter().position(|key| matches!(key, BranchKey::Branch { index: candidate, .. } if *candidate == index)))
    }

    fn branch_group_click(&mut self, position: usize, cx: &mut Context<Self>) {
        let Some(row) = self.nav.branch_model.rows.get(position).copied() else {
            return;
        };
        match row {
            BranchRow::Group(group) => match group {
                BranchGroup::Recent => self.nav.recent_open = !self.nav.recent_open,
                BranchGroup::Local => self.nav.local_open = !self.nav.local_open,
                BranchGroup::Remote => self.nav.remote_open = !self.nav.remote_open,
                BranchGroup::Tags => self.nav.tags_open = !self.nav.tags_open,
            },
            BranchRow::Folder {
                index, end, group, ..
            } => {
                let branch = &self.nav.branches[index];
                let key = folder_key(branch, end, group).into_owned();
                if !self.nav.branch_folders.remove(&key) {
                    if self.nav.branch_folders.len() >= 4096
                        || self
                            .nav
                            .branch_folders
                            .iter()
                            .map(String::len)
                            .sum::<usize>()
                            + key.len()
                            > 512 * 1024
                    {
                        self.report_push_error(
                            "The expanded branch folders exceed their cache limit.".into(),
                            cx,
                        );
                        return;
                    }
                    self.nav.branch_folders.insert(key);
                }
            }
            _ => return,
        };
        self.build_branch_model(cx);
        self.select_branch_node(position, cx);
        self.nav.branch_actions = None;
        self.nav.selection_changed = true;
        self.record_branch_expansion(cx);
        cx.notify();
    }

    fn refresh_branch_settings(&mut self, cx: &mut Context<Self>) {
        if self.popup != Some(Popup::Branches) {
            return;
        }
        let node = self.nav.group_row.and_then(|row| self.branch_node(row));
        if self.nav.branch_actions.is_some()
            || self.nav.settings_open
            || self.nav.group_cursor.is_some()
        {
            self.build_branch_model(cx);
        } else {
            let selected = self.nav.branch_model.keys.get(self.nav.cursor).copied();
            let group = self.nav.branch_model.key_group(self.nav.cursor);
            self.rebuild_branch_menu(cx);
            let cursor = match selected {
                Some(BranchKey::Action(action)) => self.nav.branch_model.action_cursor(action),
                Some(BranchKey::Branch { index, .. }) => self.branch_key_cursor(index, group),
                Some(BranchKey::Node { row }) => self
                    .nav
                    .branch_model
                    .keys
                    .iter()
                    .position(|key| *key == BranchKey::Node { row }),
                None => None,
            };
            if let Some(cursor) = cursor {
                self.nav.cursor = cursor;
                self.scroll_branch_selection(cx);
            }
        }
        if !self.nav.settings_open
            && self.nav.branch_actions.is_none()
            && let Some(node) = node
        {
            if let Some(row) = self.branch_node_position(&node) {
                self.select_branch_node(row, cx);
            } else {
                self.rebuild_branch_menu(cx);
            }
        }
    }

    fn save_menu_value<T: Stored>(
        value: Arc<T>,
        pending: Arc<Pending<T>>,
        project: PathBuf,
        active: fn(&Self, &Arc<Pending<T>>) -> bool,
        restore: fn(&mut Self, Arc<T>, &mut Context<Self>),
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let revision = pending.advance();
        let timer = cx.background_executor().timer(Duration::from_millis(25));
        cx.spawn(async move |this, cx| {
            timer.await;
            let writer = pending.clone();
            let result = cx
                .background_spawn(async move { writer.save_if_current(&project, value, revision) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !active(this, &pending) || !pending.is_current(revision) {
                    return;
                }
                match result {
                    Ok(_) => {
                        if this.watch_diagnostics {
                            rustgit_client::diagnostic!("MENU_SAVED {label} revision={revision}");
                        }
                    }
                    Err(error) => {
                        if let Ok(Some(saved)) = pending.rollback(revision) {
                            restore(this, saved, cx);
                        }
                        let message = format!("{label}: {error}");
                        if this.watch_diagnostics {
                            rustgit_client::diagnostic!("MENU_ERROR {message}");
                        }
                        this.report_push_error(message, cx);
                    }
                }
            });
        })
    }

    fn schedule_branch_preferences(&mut self, cx: &mut Context<Self>) {
        if !self.nav.menu_loaded {
            return;
        }
        let Some(repo) = &self.repo else {
            return;
        };
        self.nav.preferences_task.take();
        self.nav.preferences_task = Some(Self::save_menu_value(
            self.nav.preferences.clone(),
            self.nav.preferences_io.clone(),
            repo.root.clone(),
            |this, pending| Arc::ptr_eq(&this.nav.preferences_io, pending),
            |this, saved, cx| {
                this.nav.preferences = saved;
                this.refresh_branch_settings(cx);
                cx.notify();
            },
            "Cannot save the branch preferences",
            cx,
        ));
    }

    fn toggle_branch_favorite(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy || !self.nav.menu_loaded {
            return;
        }
        let Some(repo) = &self.repo else {
            return;
        };
        let project = repo.root.clone();
        let branch = &self.nav.branches[index];
        let reference = branch.reference.clone();
        let group = self.nav.branch_model.key_group(self.nav.cursor);
        match Arc::make_mut(&mut self.nav.favorites).toggle(branch) {
            Ok(favorite) => {
                self.nav.favorites_task.take();
                self.nav.favorites_task = Some(Self::save_menu_value(
                    self.nav.favorites.clone(),
                    self.nav.favorites_io.clone(),
                    project,
                    |this, pending| Arc::ptr_eq(&this.nav.favorites_io, pending),
                    |this, saved, cx| {
                        this.nav.favorites = saved;
                        this.refresh_branch_settings(cx);
                        cx.notify();
                    },
                    "Cannot save favorite branches",
                    cx,
                ));
                self.rebuild_branch_menu(cx);
                self.nav.cursor = self
                    .nav
                    .branches
                    .iter()
                    .position(|branch| branch.reference == reference)
                    .and_then(|index| self.branch_key_cursor(index, group))
                    .unwrap_or(self.nav.branch_model.preferred);
                self.nav.selection_changed = true;
                self.scroll_branch_selection(cx);
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!(
                        "BRANCH_FAVORITE reference={reference:?} selected={favorite}"
                    );
                }
            }
            Err(error) => self.report_push_error(error.to_string(), cx),
        }
        cx.notify();
    }

    fn apply_branch_expansion(&mut self) {
        self.nav.local_open = self.nav.expansion.local;
        self.nav.remote_open = self.nav.expansion.remote;
        self.nav.recent_open = self.nav.expansion.recent;
        self.nav.tags_open = self.nav.expansion.tags;
        self.nav.branch_folders = self.nav.expansion.folders.clone();
    }

    fn record_branch_expansion(&mut self, cx: &mut Context<Self>) {
        if !self.nav.menu_loaded {
            return;
        }
        let Some(repo) = &self.repo else {
            return;
        };
        if self.nav.expansion.matches(
            self.nav.local_open,
            self.nav.remote_open,
            self.nav.recent_open,
            self.nav.tags_open,
            &self.nav.branch_folders,
        ) {
            return;
        }
        let state = Expansion::capture(
            self.nav.local_open,
            self.nav.remote_open,
            self.nav.recent_open,
            self.nav.tags_open,
            &self.nav.branch_folders,
        );
        if state == *self.nav.expansion {
            return;
        }
        self.nav.expansion = Arc::new(state);
        self.nav.expansion_task.take();
        self.nav.expansion_task = Some(Self::save_menu_value(
            self.nav.expansion.clone(),
            self.nav.expansion_io.clone(),
            repo.root.clone(),
            |this, pending| Arc::ptr_eq(&this.nav.expansion_io, pending),
            |this, saved, cx| {
                this.nav.expansion = saved;
                this.apply_branch_expansion();
                this.refresh_branch_settings(cx);
                cx.notify();
            },
            "Cannot save the branch tree state",
            cx,
        ));
    }

    pub(super) fn flush_navigation(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.nav.menu_loaded {
            return true;
        }
        self.record_branch_expansion(cx);
        self.nav.preferences_task.take();
        self.nav.favorites_task.take();
        self.nav.expansion_task.take();
        let Some(repo) = &self.repo else {
            return true;
        };
        for (label, result) in [
            (
                "Cannot save the branch preferences",
                self.nav
                    .preferences_io
                    .flush(&repo.root, self.nav.preferences.clone()),
            ),
            (
                "Cannot save favorite branches",
                self.nav
                    .favorites_io
                    .flush(&repo.root, self.nav.favorites.clone()),
            ),
            (
                "Cannot save the branch tree state",
                self.nav
                    .expansion_io
                    .flush(&repo.root, self.nav.expansion.clone()),
            ),
        ] {
            if let Err(error) = result {
                let message = format!("{label}: {error}");
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!("MENU_ERROR {message}");
                }
                self.report_push_error(message, cx);
                return false;
            }
        }
        true
    }

    pub(super) fn resize_branch_popup(&mut self, position: Point<Pixels>) {
        let left = self.nav.resize_origin.x;
        let width = (f32::from(position.x - left) + 4.).clamp(
            300.,
            (f32::from(self.nav.viewport_width - left) - 8.).max(300.),
        );
        let height = (f32::from(position.y - self.nav.resize_origin.y) + 4.).clamp(
            250.,
            (f32::from(self.nav.viewport_height - self.nav.branch_anchor.y) - 8.).max(250.),
        );
        Arc::make_mut(&mut self.nav.preferences).size = Some([width, height]);
    }

    fn branch_popup_width(&self) -> f32 {
        self.nav
            .preferences
            .size
            .map_or(374., |size| size[0])
            .min((f32::from(self.nav.viewport_width) - 16.).max(300.))
    }

    fn branch_list_height(&self) -> f32 {
        let header = self.branch_header_height();
        let desired = self.nav.preferences.size.map_or_else(
            || (header + self.nav.branch_model.rows.len().clamp(1, 15) as f32 * 24.).max(310.),
            |size| size[1],
        );
        (desired
            .min((f32::from(self.nav.viewport_height - self.nav.branch_anchor.y) - 8.).max(250.))
            - header)
            .max(24.)
    }

    fn branch_header_height(&self) -> f32 {
        let count = self
            .nav
            .branch_model
            .actions
            .iter()
            .filter(|show| **show)
            .count();
        58. + count as f32 * 24.
            + if count > 0 { 17. } else { 0. }
            + if self.nav.branch_model.actions[0]
                && self.nav.branch_model.actions[1..].iter().any(|show| *show)
            {
                17.
            } else {
                0.
            }
    }

    pub(super) fn finish_branch_resize(&mut self, cx: &mut Context<Self>) {
        if matches!(self.split, Some(Split::Branches)) {
            if self.watch_diagnostics {
                rustgit_client::diagnostic!("BRANCH_SIZE {:?}", self.nav.preferences.size);
            }
            self.schedule_branch_preferences(cx);
        }
        self.split = None;
    }

    fn toggle_branch_setting(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.nav.menu_loaded {
            return;
        }
        let preferences = Arc::make_mut(&mut self.nav.preferences);
        if index == 0 {
            preferences.filter_actions = !preferences.filter_actions;
        } else if index == 1 {
            preferences.group_by_directory = !preferences.group_by_directory;
        } else if index == 2 {
            preferences.show_recent = !preferences.show_recent;
        } else {
            preferences.show_tags = !preferences.show_tags;
        }
        self.nav.settings_open = false;
        self.rebuild_branch_menu(cx);
        if let Some(selection) = self.nav.settings_selection.take() {
            self.restore_branch_selection(selection, cx);
        }
        self.schedule_branch_preferences(cx);
        if index == 3 {
            self.request(
                Request::Navigation(self.snapshot.branch.clone(), Some(*self.nav.preferences)),
                cx,
            );
        }
        self.navigation_tree_mode(true, cx);
        window.focus(&self.nav.search.read(cx).focus);
        cx.notify();
    }

    fn branch_action_indices(&self, branch: &Branch) -> &'static [usize] {
        if self.nav.has_remotes && branch.local && !branch.tag {
            &[0, 1, 6, 5, UPDATE_BRANCH_ACTION, 2, 3, 4]
        } else if branch.local {
            &[0, 1, 6, 5, 2, 3, 4]
        } else if !branch.tag {
            &[0, 1, 6, 5, 4]
        } else {
            &[0, 1, 6, 5]
        }
    }

    fn branch_action_enabled(&self, branch: &Branch, action: usize) -> bool {
        if action == UPDATE_BRANCH_ACTION {
            return self.nav.has_remotes
                && !self.busy
                && branch.local
                && !branch.tag
                && !branch.upstream.is_empty();
        }
        if action == 6 {
            return self.snapshot.branch == "HEAD"
                || self.nav.branches.iter().any(|branch| branch.current);
        }
        if action == 4 {
            return !self.busy && !branch.tag && !branch.current;
        }
        if action == 5 {
            let current = (branch.local && !branch.tag && branch.name == self.snapshot.branch)
                || (branch.tag
                    && self.snapshot.branch == "HEAD"
                    && self.nav.current_tag.as_deref() == Some(&branch.name));
            let born = self.snapshot.branch == "HEAD"
                || self.nav.branches.iter().any(|branch| branch.current);
            return !current && born;
        }
        true
    }

    fn delete_menu_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.popup != Some(Popup::Branches) || self.nav.settings_open {
            return;
        }
        let Some(BranchSelection::Branch(reference, _)) = self.branch_selection() else {
            return;
        };
        let Some(branch) = self
            .nav
            .branches
            .iter()
            .find(|branch| {
                branch.reference == reference.as_ref() && self.branch_action_enabled(branch, 4)
            })
            .cloned()
        else {
            return;
        };
        self.popup = None;
        window.focus(&self.focus);
        if branch.local {
            self.request(Request::DeleteBranch(branch), cx);
        } else if let Some(repo) = &self.repo {
            let root = repo.root.clone();
            let confirm = window.prompt(
                PromptLevel::Warning,
                "Delete Remote Branch",
                Some(&format!("Delete '{}' on the remote?", branch.name)),
                &["Delete", "Cancel"],
                cx,
            );
            cx.spawn(async move |owner, cx| {
                if confirm.await == Ok(0) {
                    let _ = owner.update(cx, |this, cx| {
                        if this.repo.as_ref().is_some_and(|repo| repo.root == root) {
                            this.request(Request::DeleteRemoteBranch(branch), cx);
                        }
                    });
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn open_branch_submenu(
        &mut self,
        reference: &str,
        group: BranchGroup,
        y: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .nav
            .branches
            .iter()
            .position(|branch| branch.reference == reference)
        else {
            return;
        };
        self.nav.cursor = 0;
        self.nav.group_cursor = None;
        self.nav.group_row = None;
        self.nav.settings_open = false;
        self.nav.branch_actions = Some(index);
        self.nav.branch_actions_group = Some(group);
        self.nav.submenu_y = y - px(12.);
        window.focus(&self.nav.submenu_focus);
        cx.notify();
    }

    fn nav_menu_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "NAV_MOVE delta={} child={:?} cursor={}",
                delta,
                self.nav.branch_actions,
                self.nav.cursor
            );
        }
        let previous = self.nav.cursor;
        self.nav.group_row = None;
        let tree = self.popup == Some(Popup::Branches)
            && !self.nav.settings_open
            && self.nav.branch_actions.is_none();
        if tree {
            self.navigation_tree_mode(true, cx);
        }
        let length = if self.popup == Some(Popup::Repositories) {
            2 + self.repository_paths().count()
        } else if self.nav.settings_open {
            4
        } else if let Some(index) = self.nav.branch_actions {
            self.branch_action_indices(&self.nav.branches[index]).len()
        } else {
            self.nav.branch_model.keys.len()
        };
        if tree && let Some((first, last)) = self.nav.group_cursor.take() {
            self.nav.cursor = if delta < 0 {
                self.nav.branch_model.navigate(last, delta + 1)
            } else {
                self.nav.branch_model.navigate(first, (delta - 1).max(0))
            };
        } else if tree {
            self.nav.cursor = self.nav.branch_model.navigate(self.nav.cursor, delta);
        } else if let Some(index) = self
            .nav
            .branch_actions
            .filter(|_| self.popup == Some(Popup::Branches) && !self.nav.settings_open)
        {
            let branch = &self.nav.branches[index];
            let actions = self.branch_action_indices(branch);
            let previous = actions
                .iter()
                .position(|action| *action == self.nav.cursor)
                .unwrap_or(0);
            let mut position = if delta.abs() > 1 {
                (previous as isize + delta).clamp(0, actions.len() as isize - 1) as usize
            } else {
                (previous as isize + delta).rem_euclid(actions.len() as isize) as usize
            };
            for _ in 0..actions.len() {
                if self.branch_action_enabled(branch, actions[position]) {
                    break;
                }
                position = (position as isize + if delta < 0 { -1 } else { 1 })
                    .rem_euclid(actions.len() as isize) as usize;
            }
            self.nav.cursor = actions[position];
        } else if length > 0 {
            self.nav.cursor = if delta.abs() > 1 {
                (self.nav.cursor as isize + delta).clamp(0, length as isize - 1) as usize
            } else {
                (self.nav.cursor as isize + delta).rem_euclid(length as isize) as usize
            };
        }
        if self.popup == Some(Popup::Branches)
            && self.nav.branch_actions.is_none()
            && !self.nav.settings_open
        {
            self.nav.selection_changed = true;
            self.scroll_branch_selection(cx);
            self.record_branch_expansion(cx);
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "BRANCH_CURSOR {:?} group={:?}",
                    self.nav.branch_model.keys.get(self.nav.cursor),
                    self.nav.branch_model.key_group(self.nav.cursor)
                );
                self.report_branch_selection();
            }
        }
        if self.popup == Some(Popup::Repositories) && self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "REPOSITORIES move previous={previous} delta={delta} cursor={}",
                self.nav.cursor
            );
        }
        if !tree && self.popup == Some(Popup::Branches) && self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "MENU_CURSOR settings={} cursor={}",
                self.nav.settings_open,
                self.nav.cursor
            );
        }
        cx.notify();
    }

    fn repository_paths(&self) -> impl Iterator<Item = &Path> {
        self.repo.iter().map(|repo| repo.root.as_path()).chain(
            self.nav
                .recent
                .iter()
                .filter(|project| {
                    !self
                        .repo
                        .as_ref()
                        .is_some_and(|repo| same_path(&project.path, &repo.root))
                })
                .map(|project| project.path.as_path()),
        )
    }

    fn repository_row(&self, path: &Path) -> Option<usize> {
        self.repository_paths()
            .position(|candidate| same_path(candidate, path))
            .map(|index| index + 2)
    }

    fn open_menu_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        window.focus(&self.focus);
        self.open_repository_at(path, window, cx);
        cx.notify();
    }

    fn repository_choices(&self) -> impl Iterator<Item = RecentProject> + '_ {
        self.repo
            .iter()
            .map(|repo| RecentProject {
                path: repo.root.clone(),
                name: repo.name(),
                branch: self.snapshot.branch.clone(),
            })
            .chain(
                self.nav
                    .recent
                    .iter()
                    .filter(|project| {
                        !self
                            .repo
                            .as_ref()
                            .is_some_and(|repo| same_path(&project.path, &repo.root))
                    })
                    .cloned(),
            )
    }

    fn nav_menu_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "NAV_ACCEPT child={:?} cursor={} search={} menu={} submenu={}",
                self.nav.branch_actions,
                self.nav.cursor,
                self.nav.search.read(cx).focus.is_focused(window),
                self.nav.menu_focus.is_focused(window),
                self.nav.submenu_focus.is_focused(window)
            );
        }
        if self.popup == Some(Popup::Repositories) {
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "REPOSITORIES accept cursor={} choices={:?}",
                    self.nav.cursor,
                    self.repository_choices()
                        .map(|project| project.name)
                        .collect::<Vec<_>>()
                );
            }
            match self.nav.cursor {
                0 => self.open(&Open, window, cx),
                1 => self.show_navigation_form(Form::Clone, window, cx),
                index => {
                    let path = self.repository_paths().nth(index - 2).map(Path::to_owned);
                    if let Some(path) = path {
                        self.open_menu_project(path, window, cx);
                    }
                }
            }
        } else if self.nav.settings_open {
            self.toggle_branch_setting(self.nav.cursor, window, cx);
        } else if let Some(index) = self.nav.branch_actions {
            let branch = self.nav.branches[index].clone();
            if !self.branch_action_enabled(&branch, self.nav.cursor) {
                return;
            }
            match self.nav.cursor {
                0 => {
                    self.popup = None;
                    self.request(Request::CheckoutBranch(branch), cx);
                }
                1 => self.show_navigation_form(Form::Branch, window, cx),
                2 => {
                    self.popup = None;
                    if branch.local {
                        self.push_branch(Some(branch.name), window, cx);
                    }
                }
                3 => self.show_navigation_form(Form::Rename, window, cx),
                4 => self.delete_menu_branch(window, cx),
                5 => {
                    self.popup = None;
                    self.request(
                        Request::MergeBranch(branch, self.snapshot.branch.clone()),
                        cx,
                    );
                    window.focus(&self.focus);
                }
                6 => self.open_working_comparison(branch, window, cx),
                UPDATE_BRANCH_ACTION => {
                    self.popup = None;
                    self.request(Request::UpdateBranch(branch), cx);
                    window.focus(&self.focus);
                }
                _ => {}
            }
        } else {
            if let Some(row) = self.nav.group_row {
                self.navigation_tree_mode(true, cx);
                self.branch_group_click(row, cx);
                return;
            }
            match self.nav.branch_model.keys.get(self.nav.cursor).copied() {
                Some(BranchKey::Action(0)) => {
                    self.popup = None;
                    self.commit_action(&CommitAction, window, cx);
                }
                Some(BranchKey::Action(1)) => self.show_navigation_form(Form::Branch, window, cx),
                Some(BranchKey::Action(2)) => self.show_navigation_form(Form::Worktree, window, cx),
                Some(BranchKey::Action(3)) => self.show_navigation_form(Form::Revision, window, cx),
                Some(BranchKey::Branch { index, row }) => {
                    self.navigation_tree_mode(true, cx);
                    self.nav.group_cursor = None;
                    self.nav.group_row = None;
                    self.nav.branch_actions = Some(index);
                    self.nav.branch_actions_group =
                        self.nav.branch_model.key_group(self.nav.cursor);
                    self.nav.cursor = 0;
                    self.nav.submenu_y = self.nav.branch_anchor.y
                        + px(self.branch_header_height()
                            + row.saturating_sub(
                                self.nav
                                    .branch_scroll
                                    .0
                                    .borrow()
                                    .base_handle
                                    .logical_scroll_top()
                                    .0,
                            ) as f32
                                * 24.);
                    window.focus(&self.nav.submenu_focus);
                }
                _ => {}
            }
        }
        cx.notify();
    }

    pub(super) fn navigation_overlay(&self, popup: Popup, cx: &mut Context<Self>) -> AnyElement {
        if popup == Popup::NavigationForm {
            return self.navigation_form(cx);
        }
        let repo_menu = popup == Popup::Repositories;
        let anchor = if repo_menu {
            self.nav.repository_anchor
        } else {
            self.nav.branch_anchor
        };
        let width = if repo_menu {
            714.
        } else {
            self.branch_popup_width()
        };
        let left = anchor
            .x
            .min(self.nav.viewport_width - px(width + 8.))
            .max(px(4.));
        let content = if repo_menu {
            crate::scrollbar::viewport(
                div()
                    .id("repository-menu-list")
                    .max_h(px(650.))
                    .overflow_y_scroll()
                    .child(self.repositories_menu(cx)),
                &self.nav.repository_scroll,
                "repository-menu-scrollbar",
                Axis::Vertical,
            )
            .into_any_element()
        } else {
            self.branches_menu(cx)
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if this.popup == Some(Popup::Repositories) {
                    this.nav.repository_mouse_position = Some(event.position);
                }
                if matches!(this.split, Some(Split::Branches))
                    && event.pressed_button == Some(MouseButton::Left)
                {
                    this.resize_branch_popup(event.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_branch_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_branch_resize(cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.popup = None;
                    window.focus(&this.focus);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("navigation-menu")
                    .absolute()
                    .left(left)
                    .top(anchor.y)
                    .w(px(width))
                    .bg(rgb(CHROME))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(0x393b40))
                    .shadow_lg()
                    .track_focus(&self.nav.menu_focus)
                    .key_context("NavigationMenu")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_action(cx.listener(|this, _: &MenuNext, _, cx| this.nav_menu_move(1, cx)))
                    .on_action(cx.listener(|this, _: &MenuPageNext, _, cx| {
                        let rows = (this.branch_list_height() / 24.).floor().max(1.) as isize;
                        this.nav_menu_move(rows, cx)
                    }))
                    .on_action(cx.listener(|this, _: &MenuPagePrevious, _, cx| {
                        let rows = (this.branch_list_height() / 24.).floor().max(1.) as isize;
                        this.nav_menu_move(-rows, cx)
                    }))
                    .on_action(cx.listener(|this, _: &MenuFirst, window, cx| {
                        this.nav_menu_boundary(false, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &MenuLast, window, cx| {
                        this.nav_menu_boundary(true, window, cx);
                    }))
                    .on_action(
                        cx.listener(|this, _: &MenuPrevious, _, cx| this.nav_menu_move(-1, cx)),
                    )
                    .on_action(cx.listener(|this, _: &MenuAccept, window, cx| {
                        this.nav_menu_accept(window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &MenuDeleteBranch, window, cx| {
                        this.delete_menu_branch(window, cx)
                    }))
                    .capture_action(cx.listener(|this, _: &crate::input::Delete, window, cx| {
                        if this.nav.tree_keyboard {
                            this.delete_menu_branch(window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_action(cx.listener(|this, _: &MenuLeft, window, cx| {
                        this.branch_horizontal(false, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &MenuRight, window, cx| {
                        this.branch_horizontal(true, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &MenuCancel, window, cx| {
                        this.close_navigation_child(window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &MenuFind, window, cx| {
                        if this.popup != Some(Popup::Branches) {
                            return;
                        }
                        this.navigation_tree_mode(false, cx);
                        window.focus(&this.nav.search.read(cx).focus);
                    }))
                    .capture_action(cx.listener(|this, _: &crate::input::Left, window, cx| {
                        if this.nav.tree_keyboard {
                            this.branch_horizontal(false, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &crate::input::Right, window, cx| {
                        if this.nav.tree_keyboard {
                            this.branch_horizontal(true, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &crate::input::Home, window, cx| {
                        if this.nav.tree_keyboard {
                            this.nav_menu_boundary(false, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &crate::input::End, window, cx| {
                        if this.nav.tree_keyboard {
                            this.nav_menu_boundary(true, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &crate::input::Down, _, cx| {
                        this.nav_menu_move(1, cx);
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(|this, _: &crate::input::Up, _, cx| {
                        this.nav_menu_move(-1, cx);
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(|this, _: &crate::input::Newline, window, cx| {
                        this.nav_menu_accept(window, cx);
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(
                        |this, _: &crate::input::DocumentStart, window, cx| {
                            if this.nav.tree_keyboard {
                                this.nav_menu_boundary(false, window, cx);
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .capture_action(cx.listener(
                        |this, _: &crate::input::DocumentEnd, window, cx| {
                            if this.nav.tree_keyboard {
                                this.nav_menu_boundary(true, window, cx);
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .child(content),
            )
            .when(!repo_menu && self.nav.branch_actions.is_some(), |view| {
                view.child(self.branch_actions_menu(left + px(width - 2.), cx))
            })
            .when(!repo_menu && self.nav.settings_open, |view| {
                view.child(self.branch_settings_menu(
                    left + px(width - 318.),
                    anchor.y + px(45.),
                    cx,
                ))
            })
            .into_any_element()
    }

    fn repositories_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let choices = self.repository_choices();
        let mut view = div().p(px(7.)).flex().flex_col();
        for (index, (label, image)) in [("Open…", "folder"), ("Clone Repository…", "branch")]
            .into_iter()
            .enumerate()
        {
            view = view.child(menu_row(index, self.nav.cursor, label, image, "").on_click(
                cx.listener(move |this, _, window, cx| {
                    this.nav.cursor = index;
                    this.nav_menu_accept(window, cx);
                }),
            ));
        }
        for (index, project) in choices.enumerate() {
            if index == 0 || index == usize::from(self.repo.is_some()) {
                view = view.child(menu_separator()).child(
                    div().h(px(24.)).px(px(8.)).text_color(rgb(MUTED)).child(
                        if index == 0 && self.repo.is_some() {
                            "Open Projects"
                        } else {
                            "Recent Projects"
                        },
                    ),
                );
            }
            let row = index + 2;
            let name = project.name.clone();
            let path = Arc::new(project.path.clone());
            let hover_path = path.clone();
            view = view.child(
                div()
                    .id((
                        SharedString::from(format!("recent-project:{}", project.path.display())),
                        0usize,
                    ))
                    .w_full()
                    .h(px(72.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(4.))
                    .flex()
                    .gap(px(8.))
                    .bg(rgb(if self.nav.cursor == row {
                        0x263b60
                    } else {
                        CHROME
                    }))
                    .hover(|view| view.bg(rgb(SELECTED)))
                    .child(project_avatar(&name))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(name)
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .text_ellipsis()
                                    .child(
                                        project
                                            .path
                                            .to_string_lossy()
                                            .replace('/', std::path::MAIN_SEPARATOR_STR),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(icon("branch"))
                                    .child(project.branch),
                            ),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        if this.nav.repository_mouse_position == Some(event.position) {
                            return;
                        }
                        this.nav.repository_mouse_position = Some(event.position);
                        let Some(row) = this.repository_row(&hover_path) else {
                            return;
                        };
                        if this.nav.cursor != row {
                            if this.watch_diagnostics {
                                rustgit_client::diagnostic!(
                                    "REPOSITORIES hover previous={} cursor={row}",
                                    this.nav.cursor
                                );
                            }
                            this.nav.cursor = row;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_menu_project((*path).clone(), window, cx);
                    })),
            );
        }
        view.into_any_element()
    }

    fn branch_actions_menu(&self, left: Pixels, cx: &mut Context<Self>) -> AnyElement {
        if let Some(index) = self.nav.branch_actions {
            let branch = &self.nav.branches[index];
            let actions = self.branch_action_indices(branch);
            let separators = if branch.local { 2. } else { 0. };
            let height = px(46. + 24. * actions.len() as f32 + 17. * separators);
            let mut view = div()
                .id("branch-actions")
                .absolute()
                .left(left.min(self.nav.viewport_width - px(278.)).max(px(4.)))
                .top(
                    self.nav
                        .submenu_y
                        .min(self.nav.viewport_height - height)
                        .max(px(40.)),
                )
                .w(px(270.))
                .bg(rgb(CHROME))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(0x393b40))
                .shadow_lg()
                .occlude()
                .track_focus(&self.nav.submenu_focus)
                .key_context("NavigationMenu")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|this, _: &MenuFirst, _, cx| {
                    this.nav.cursor = this
                        .nav
                        .branch_actions
                        .and_then(|index| {
                            let branch = &this.nav.branches[index];
                            this.branch_action_indices(branch)
                                .iter()
                                .copied()
                                .find(|action| this.branch_action_enabled(branch, *action))
                        })
                        .unwrap_or(0);
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &MenuLast, _, cx| {
                    this.nav.cursor = this
                        .nav
                        .branch_actions
                        .and_then(|index| {
                            let branch = &this.nav.branches[index];
                            this.branch_action_indices(branch)
                                .iter()
                                .rev()
                                .copied()
                                .find(|action| this.branch_action_enabled(branch, *action))
                        })
                        .unwrap_or(0);
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &MenuNext, _, cx| this.nav_menu_move(1, cx)))
                .on_action(cx.listener(|this, _: &MenuPrevious, _, cx| this.nav_menu_move(-1, cx)))
                .on_action(
                    cx.listener(|this, _: &MenuAccept, window, cx| {
                        this.nav_menu_accept(window, cx)
                    }),
                )
                .on_action(cx.listener(|this, _: &MenuLeft, window, cx| {
                    this.close_navigation_child(window, cx)
                }))
                .on_action(cx.listener(|this, _: &MenuCancel, window, cx| {
                    this.close_navigation_child(window, cx)
                }))
                .on_action(cx.listener(|this, _: &MenuDeleteBranch, window, cx| {
                    this.delete_menu_branch(window, cx)
                }))
                .when(self.watch_diagnostics, |view| {
                    let focus = self.nav.submenu_focus.clone();
                    view.child(
                        canvas(
                            |_, _, _| (),
                            move |_, _, window, _| {
                                rustgit_client::diagnostic!(
                                    "BRANCH_ACTIONS_READY index={} focused={}",
                                    index,
                                    focus.is_focused(window)
                                );
                            },
                        )
                        .absolute()
                        .size_0(),
                    )
                })
                .p(px(8.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(28.))
                        .px(px(8.))
                        .text_color(rgb(MUTED))
                        .child(branch.name.clone()),
                );
            for &index in actions {
                let label = match index {
                    0 => "Checkout".into(),
                    1 => "New Branch…".into(),
                    2 => "Push…".into(),
                    3 => "Rename…".into(),
                    4 => "Delete".into(),
                    5 => format!("Merge '{}' into '{}'", branch.name, self.snapshot.branch),
                    UPDATE_BRANCH_ACTION => "Update".into(),
                    _ => "Show Diff with Working Tree".into(),
                };
                if index == 3
                    || index == UPDATE_BRANCH_ACTION
                    || (index == 2 && !actions.contains(&UPDATE_BRANCH_ACTION))
                {
                    view = view.child(menu_separator());
                }
                view = view.child(
                    menu_row(
                        index,
                        self.nav.cursor,
                        &label,
                        match index {
                            2 => "push",
                            4 => "close",
                            UPDATE_BRANCH_ACTION => "",
                            _ => "branch",
                        },
                        if index == 4 { "Delete" } else { "" },
                    )
                    .opacity(if !self.branch_action_enabled(branch, index) {
                        0.4
                    } else {
                        1.
                    })
                    .when(index == UPDATE_BRANCH_ACTION, |row| {
                        let description = if self.busy {
                            "A Git operation is in progress.".into()
                        } else if branch.upstream.is_empty() {
                            format!("Tracked branch is not configured for '{}'", branch.name)
                        } else if branch.current {
                            format!("Pull changes from {} into this branch.", branch.upstream)
                        } else {
                            format!(
                                "Fetch from {} and fast-forward this branch.",
                                branch.upstream
                            )
                        };
                        row.tooltip(move |_, cx| {
                            cx.new(|_| Hint(description.clone().into())).into()
                        })
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.nav.cursor = index;
                        this.nav_menu_accept(window, cx);
                    })),
                );
            }
            return view.into_any_element();
        }
        div().into_any_element()
    }

    fn branch_settings_menu(
        &self,
        left: Pixels,
        top: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut view =
            div()
                .id("branch-settings")
                .absolute()
                .left(left.max(px(4.)))
                .top(top)
                .w(px(310.))
                .p(px(8.))
                .bg(rgb(CHROME))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(0x393b40))
                .shadow_lg()
                .occlude()
                .track_focus(&self.nav.submenu_focus)
                .key_context("NavigationMenu")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|this, _: &MenuFirst, _, cx| {
                    this.nav.cursor = 0;
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &MenuLast, _, cx| {
                    this.nav.cursor = 3;
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &MenuNext, _, cx| this.nav_menu_move(1, cx)))
                .on_action(cx.listener(|this, _: &MenuPrevious, _, cx| this.nav_menu_move(-1, cx)))
                .on_action(cx.listener(|this, _: &MenuAccept, window, cx| {
                    this.toggle_branch_setting(this.nav.cursor, window, cx)
                }))
                .on_action(cx.listener(|this, _: &MenuLeft, window, cx| {
                    this.close_navigation_child(window, cx)
                }))
                .on_action(cx.listener(|this, _: &MenuCancel, window, cx| {
                    this.close_navigation_child(window, cx)
                }));
        for (index, (label, value)) in [
            (
                "Show Actions in Search Results",
                self.nav.preferences.filter_actions,
            ),
            (
                "Group by Directory",
                self.nav.preferences.group_by_directory,
            ),
            ("Show Recent Branches", self.nav.preferences.show_recent),
            ("Show Tags", self.nav.preferences.show_tags),
        ]
        .into_iter()
        .enumerate()
        {
            view = view.child(
                div()
                    .id(("branch-setting", index))
                    .h(px(28.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(4.))
                    .bg(rgb(if self.nav.cursor == index {
                        SELECTED
                    } else {
                        CHROME
                    }))
                    .hover(|view| view.bg(rgb(SELECTED)))
                    .child(checkbox(value))
                    .child(label)
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.nav.cursor != index {
                            this.nav.cursor = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_branch_setting(index, window, cx)
                    })),
            );
        }
        view.into_any_element()
    }

    fn branches_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut view = div().p(px(10.)).flex().flex_col().child(
            div()
                .h(px(30.))
                .mb(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .border_1()
                        .border_color(rgb(0x40434a))
                        .rounded(px(4.))
                        .px(px(8.))
                        .py(px(4.))
                        .flex()
                        .gap(px(6.))
                        .child(icon("search"))
                        .child(self.nav.search.clone())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.navigation_tree_mode(false, cx);
                                window.focus(&this.nav.search.read(cx).focus);
                            }),
                        ),
                )
                .child(
                    tool("push-expand", "Restore Popup Size")
                        .when(self.nav.preferences.size.is_none(), |view| {
                            view.opacity(0.4)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if Arc::make_mut(&mut this.nav.preferences)
                                .size
                                .take()
                                .is_some()
                            {
                                this.schedule_branch_preferences(cx);
                                cx.notify();
                            }
                        })),
                )
                .child(tool("settings", "Branch Settings").on_click(cx.listener(
                    |this, _, window, cx| {
                        let selection = this.branch_selection();
                        this.nav.settings_open = !this.nav.settings_open;
                        this.nav.branch_actions = None;
                        if this.nav.settings_open {
                            this.nav.settings_selection = selection;
                            this.nav.cursor = 0;
                            window.focus(&this.nav.submenu_focus);
                        } else {
                            this.rebuild_branch_menu(cx);
                            if let Some(selection) = this.nav.settings_selection.take() {
                                this.restore_branch_selection(selection, cx);
                            }
                            this.navigation_tree_mode(true, cx);
                            window.focus(&this.nav.search.read(cx).focus);
                        }
                        cx.notify();
                    },
                ))),
        );
        for (index, (label, image, shortcut)) in ACTIONS.into_iter().enumerate() {
            if !self.nav.branch_model.actions[index] {
                continue;
            }
            if index == 1 && self.nav.branch_model.actions[0] {
                view = view.child(menu_separator());
            }
            let selected = self.nav.branch_actions.is_none()
                && !self.nav.settings_open
                && self.nav.branch_model.keys.get(self.nav.cursor)
                    == Some(&BranchKey::Action(index));
            view = view.child(
                menu_row(
                    index,
                    if selected { index } else { usize::MAX },
                    label,
                    image,
                    shortcut,
                )
                .on_click(cx.listener(move |this, _, window, cx| match index {
                    0 => {
                        this.popup = None;
                        this.commit_action(&CommitAction, window, cx);
                    }
                    1 => this.show_navigation_form(Form::Branch, window, cx),
                    2 => this.show_navigation_form(Form::Worktree, window, cx),
                    _ => this.show_navigation_form(Form::Revision, window, cx),
                })),
            );
        }
        if self.nav.branch_model.actions.iter().any(|show| *show) {
            view = view.child(menu_separator());
        }
        let height = self.branch_list_height();
        view = view.child(
            uniform_list(
                "branch-menu-list",
                self.nav.branch_model.rows.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|position| {
                            if let BranchRow::Branch {
                                index,
                                cursor,
                                depth,
                                start,
                                group,
                            } = this.nav.branch_model.rows[position]
                            {
                                let branch = &this.nav.branches[index];
                                let tracking =
                                    if branch.current && branch.name == this.snapshot.branch {
                                        this.snapshot.tracking
                                    } else {
                                        Tracking {
                                            ahead: branch.ahead,
                                            behind: branch.behind,
                                        }
                                    };
                                let reference: SharedString = branch.reference.clone().into();
                                let favorite_reference = reference.clone();
                                let context_reference = reference.clone();
                                div()
                                    .id((reference.clone(), group as usize))
                                    .w_full()
                                    .h(px(24.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .px(px(8.))
                                    .pl(px(30. + depth.min(20) as f32 * 18.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .rounded(px(4.))
                                    .bg(rgb(
                                        if this.nav.branch_actions == Some(index)
                                            && this.nav.branch_actions_group == Some(group)
                                            || this.nav.branch_actions.is_none()
                                                && !this.nav.settings_open
                                                && this.nav.cursor == cursor
                                        {
                                            SELECTED
                                        } else {
                                            CHROME
                                        },
                                    ))
                                    .hover(|view| view.bg(rgb(SELECTED)))
                                    .child(
                                        div()
                                            .id("branch-favorite")
                                            .size(px(16.))
                                            .flex_shrink_0()
                                            .child(icon(
                                                if this.nav.cursor == cursor
                                                    && !this.nav.favorites.contains(branch)
                                                {
                                                    "not-favorite"
                                                } else if branch.current
                                                    && this.nav.favorites.contains(branch)
                                                {
                                                    "current-branch"
                                                } else if branch.current {
                                                    "current-branch-plain"
                                                } else if this.nav.favorites.contains(branch) {
                                                    "favorite"
                                                } else if branch.tag {
                                                    "tag-ref"
                                                } else {
                                                    "branch"
                                                },
                                            ))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                let Some(index) =
                                                    this.nav.branches.iter().position(|branch| {
                                                        branch.reference
                                                            == favorite_reference.as_ref()
                                                    })
                                                else {
                                                    return;
                                                };
                                                this.nav.branch_actions = None;
                                                this.nav.branch_actions_group = None;
                                                this.nav.settings_open = false;
                                                this.nav.cursor = this
                                                    .branch_key_cursor(index, Some(group))
                                                    .unwrap_or(this.nav.branch_model.preferred);
                                                this.toggle_branch_favorite(index, cx);
                                                this.navigation_tree_mode(true, cx);
                                                window.focus(&this.nav.search.read(cx).focus);
                                                cx.stop_propagation();
                                            })),
                                    )
                                    .child(div().min_w_0().overflow_hidden().child(
                                        super::editor_ui::tab_title(
                                            branch.name[start..].to_owned().into(),
                                        ),
                                    ))
                                    .children(tracking_indicators(tracking, true))
                                    .child(div().flex_1())
                                    .when(!branch.upstream.is_empty(), |view| {
                                        view.child(
                                            div()
                                                .min_w_0()
                                                .max_w(relative(0.4))
                                                .overflow_hidden()
                                                .child(super::editor_ui::tab_title(
                                                    branch.upstream.clone().into(),
                                                )),
                                        )
                                    })
                                    .child(div().size(px(16.)).flex_shrink_0().child(icon("right")))
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            this.open_branch_submenu(
                                                reference.as_ref(),
                                                group,
                                                event.position().y,
                                                window,
                                                cx,
                                            );
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(
                                            move |this, event: &MouseDownEvent, window, cx| {
                                                this.open_branch_submenu(
                                                    context_reference.as_ref(),
                                                    group,
                                                    event.position.y,
                                                    window,
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            },
                                        ),
                                    )
                                    .into_any_element()
                            } else {
                                let (label, depth, expanded, folder, group, reference) =
                                    match this.nav.branch_model.rows[position] {
                                        BranchRow::Group(group) => (
                                            group.label().to_owned(),
                                            0,
                                            this.branch_group_open(group),
                                            false,
                                            group,
                                            None::<SharedString>,
                                        ),
                                        BranchRow::Folder {
                                            index,
                                            start,
                                            end,
                                            depth,
                                            expanded,
                                            group,
                                        } => (
                                            this.nav.branches[index].name[start..end].to_owned(),
                                            depth,
                                            expanded,
                                            true,
                                            group,
                                            Some(
                                                folder_reference(&this.nav.branches[index], end)
                                                    .to_owned()
                                                    .into(),
                                            ),
                                        ),
                                        _ => unreachable!(),
                                    };
                                div()
                                    .id((
                                        reference.clone().unwrap_or_else(|| group.label().into()),
                                        group as usize,
                                    ))
                                    .w_full()
                                    .h(px(24.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .bg(rgb(if this.nav.group_row == Some(position) {
                                        SELECTED
                                    } else {
                                        CHROME
                                    }))
                                    .hover(|view| view.bg(rgb(SELECTED)))
                                    .pl(px(10. + depth.min(20) as f32 * 18.))
                                    .pr(px(10.))
                                    .child(icon(if expanded { "down" } else { "right" }))
                                    .when(folder, |view| view.child(icon("branch-folder")))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(super::editor_ui::tab_title(label.into())),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let position =
                                            this.nav.branch_model.rows.iter().position(|row| {
                                                match row {
                                                    BranchRow::Group(candidate) => {
                                                        *candidate == group && reference.is_none()
                                                    }
                                                    BranchRow::Folder {
                                                        index,
                                                        end,
                                                        group: candidate,
                                                        ..
                                                    } => {
                                                        *candidate == group
                                                            && reference.as_ref().is_some_and(
                                                                |reference| {
                                                                    folder_reference(
                                                                        &this.nav.branches[*index],
                                                                        *end,
                                                                    ) == reference.as_ref()
                                                                },
                                                            )
                                                    }
                                                    _ => false,
                                                }
                                            });
                                        if let Some(position) = position {
                                            this.branch_group_click(position, cx);
                                        }
                                        this.navigation_tree_mode(true, cx);
                                        window.focus(&this.nav.search.read(cx).focus);
                                    }))
                                    .into_any_element()
                            }
                        })
                        .collect()
                }),
            )
            .with_scrollbar(&self.nav.branch_scroll)
            .w_full()
            .h(px(height)),
        );
        if self.nav.branch_model.rows.is_empty() && self.nav.branch_model.keys.is_empty() {
            view = view.child(
                div()
                    .absolute()
                    .left(px(18.))
                    .top(px(self.branch_header_height()))
                    .text_color(rgb(MUTED))
                    .child("No branches found"),
            );
        }
        view = view.child(
            div()
                .id("branch-menu-resize")
                .absolute()
                .right_0()
                .bottom_0()
                .size(px(14.))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .child(
                    div()
                        .absolute()
                        .right(px(3.))
                        .bottom(px(3.))
                        .size(px(6.))
                        .border_r_1()
                        .border_b_1()
                        .border_color(rgb(MUTED)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        this.nav.resize_origin = point(
                            event.position.x - px(this.branch_popup_width() - 7.),
                            this.nav.branch_anchor.y,
                        );
                        this.split = Some(Split::Branches);
                        cx.stop_propagation();
                    }),
                ),
        );
        view.into_any_element()
    }

    fn navigation_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, label, second, action) = match self.nav.form {
            Form::Tag => ("New Tag", "Tag name:", None, "Create Tag"),
            Form::Branch => ("New Branch", "Branch name:", None, "Create"),
            Form::Rename => ("Rename Branch", "Branch Name:", None, "Rename"),
            Form::Revision => (
                "Checkout Tag or Revision",
                "Tag or revision:",
                None,
                "Checkout",
            ),
            Form::Worktree => (
                "New Worktree",
                "New branch name:",
                Some("Directory:"),
                "Create",
            ),
            Form::Clone => (
                "Get from Version Control",
                "URL:",
                Some("Directory:"),
                "Clone",
            ),
        };
        let title = if matches!(self.nav.form, Form::Rename) {
            format!(
                "{title} {}",
                self.nav
                    .rename_branch
                    .as_ref()
                    .map_or("", |branch| branch.name.as_str())
            )
        } else {
            title.to_owned()
        };
        let validation = matches!(self.nav.form, Form::Rename)
            .then(|| self.rename_validation(cx))
            .flatten();
        let form_error = self.nav.form_error.clone().or_else(|| validation.clone());
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000060))
            .child(
                div()
                    .id("navigation-form")
                    .w(px(540.))
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .rounded(px(8.))
                    .bg(rgb(CHROME))
                    .border_1()
                    .border_color(rgb(0x40434a))
                    .key_context("NavigationForm")
                    .on_action(cx.listener(Self::submit_navigation_form))
                    .capture_action(cx.listener(|this, _: &crate::input::Newline, window, cx| {
                        this.submit_navigation_form(&FormAccept, window, cx);
                        cx.stop_propagation();
                    }))
                    .on_action(cx.listener(|this, _: &FormNext, window, cx| {
                        this.navigation_form_focus(1, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &FormPrevious, window, cx| {
                        this.navigation_form_focus(-1, window, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(form_field(label, self.nav.first.clone()))
                    .when_some(second, |view, label| {
                        view.child(form_field(label, self.nav.second.clone()))
                    })
                    .when(
                        matches!(self.nav.form, Form::Branch) || self.rename_has_upstream(),
                        |view| {
                            view.child(
                                div()
                                    .id("checkout-new-branch")
                                    .track_focus(&self.nav.checkout_focus)
                                    .key_context("NavigationFormControl")
                                    .flex()
                                    .gap(px(8.))
                                    .child(checkbox(self.nav.checkout))
                                    .child(if matches!(self.nav.form, Form::Rename) {
                                        "Unset upstream branch"
                                    } else {
                                        "Checkout branch"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav.checkout = !this.nav.checkout;
                                        cx.notify();
                                    })),
                            )
                        },
                    )
                    .when_some(form_error, |view, error| {
                        view.child(crate::scrollbar::viewport(
                            div()
                                .id("navigation-form-error")
                                .w_full()
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .whitespace_normal()
                                .text_color(rgb(0xf57e84))
                                .child(error),
                            &self.nav.error_scroll,
                            "navigation-error-scrollbar",
                            Axis::Vertical,
                        ))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                button(action)
                                    .track_focus(&self.nav.submit_focus)
                                    .key_context("NavigationFormControl")
                                    .when(self.busy || validation.is_some(), |view| {
                                        view.opacity(0.45)
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_navigation_form(&FormAccept, window, cx)
                                    })),
                            )
                            .child(
                                button("Cancel")
                                    .track_focus(&self.nav.cancel_focus)
                                    .key_context("NavigationFormControl")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.popup = None;
                                        window.focus(&this.focus);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn toggle_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from_comparison = self.comparison_tools_open || self.revisions.visible;
        self.revisions.hide();
        self.comparison_tools_open = false;
        if from_comparison && self.nav.project_open {
            window.focus(&self.nav.project_focus);
            cx.notify();
            return;
        }
        self.nav.project_open = !self.nav.project_open;
        if self.nav.project_open {
            self.nav.message_height_before_project = self.message_height;
            self.message_height = 180.;
            self.nav.project_height = self
                .nav
                .project_height
                .min((f32::from(window.viewport_size().height) - 400.).max(160.));
            window.focus(&self.nav.project_focus);
            if self.nav.directories.is_empty() {
                self.rebuild_project_rows();
                self.reload_project(cx);
            }
        } else {
            self.nav.project_anchor = self
                .nav
                .project_rows
                .get(self.nav.project_selected)
                .map(|row| (row.path.clone(), row.more));
            self.nav.project_rows = Vec::new();
            self.nav.directories = Default::default();
            self.cancel_project_reads();
            self.message_height = self.nav.message_height_before_project;
            window.focus(&self.focus);
        }
        cx.notify();
    }

    pub(super) fn reload_project(&mut self, cx: &mut Context<Self>) {
        self.reload_project_matching(|_| true, cx);
    }

    pub(super) fn reload_project_directories(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        self.reload_project_matching(
            |folder| {
                paths
                    .iter()
                    .any(|path| rustgit_client::navigation::same_path(path, folder))
            },
            cx,
        );
    }

    fn reload_project_matching(
        &mut self,
        matching: impl Fn(&Path) -> bool,
        cx: &mut Context<Self>,
    ) {
        if self.nav.project_open {
            let paths: Vec<_> = self
                .nav
                .expanded
                .iter()
                .filter(|path| {
                    matching(path)
                        && path
                            .ancestors()
                            .skip(1)
                            .all(|parent| self.nav.expanded.contains(parent))
                })
                .cloned()
                .collect();
            for path in paths {
                self.queue_project_directory(path, 0, cx);
            }
        }
    }

    pub(super) fn cancel_project_reads(&mut self) {
        self.nav.directory_loading = false;
        self.nav.directory_queue.clear();
    }

    fn next_project_read(&mut self, cx: &mut Context<Self>) {
        while let Some((path, offset)) = self.nav.directory_queue.pop_front() {
            if self.nav.expanded.contains(&path) {
                self.queue_project_directory(path, offset, cx);
                break;
            }
        }
    }

    fn queue_project_directory(&mut self, path: PathBuf, offset: usize, cx: &mut Context<Self>) {
        if self.busy || self.repo.is_none() {
            return;
        }
        if !self.nav.expanded.contains(&path) {
            return;
        }
        if self.nav.directory_loading {
            if self.nav.directory_queue.len() < 64
                && !self.nav.directory_queue.contains(&(path.clone(), offset))
            {
                self.nav.directory_queue.push_back((path, offset));
            }
        } else {
            self.nav.directory_loading = true;
            self.request(Request::ProjectDirectory(path, offset), cx);
        }
    }

    pub(super) fn receive_project_directory(
        &mut self,
        directory: Directory,
        cx: &mut Context<Self>,
    ) {
        self.nav.directory_loading = false;
        if !self.nav.project_open || !self.nav.expanded.contains(&directory.path) {
            self.next_project_read(cx);
            return;
        }
        let Directory {
            path,
            offset,
            entries,
            more,
        } = directory;
        let page = ProjectDirectory {
            entries: entries
                .into_iter()
                .map(|entry| ProjectEntry {
                    path: Arc::from(entry.path),
                    directory: entry.directory,
                    expandable: entry.expandable,
                })
                .collect(),
            more,
        };
        let retained = self
            .nav
            .directories
            .iter()
            .filter(|(current, _)| offset > 0 || *current != &path)
            .map(|(_, page)| page.allocated_bytes())
            .sum::<usize>();
        if retained + page.allocated_bytes() > 8 * 1024 * 1024 {
            self.error = true;
            self.status =
                "The project tree cache is full. Collapse a folder before loading more.".into();
            self.nav.directory_queue.clear();
            cx.notify();
            return;
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "PROJECT directory={:?} offset={} entries={} more={}",
                path,
                offset,
                page.entries.len(),
                more
            );
        }
        self.status.clear();
        if offset > 0 {
            if let Some(current) = self.nav.directories.get_mut(&path)
                && current.entries.len() == offset
            {
                current.entries.reserve_exact(page.entries.len());
                current.entries.extend(page.entries);
                current.more = more;
            }
        } else {
            let has_children = more || !page.entries.is_empty();
            if let Some(parent) = path.parent()
                && let Some(parent) = self.nav.directories.get_mut(parent)
                && let Some(entry) = parent
                    .entries
                    .iter_mut()
                    .find(|entry| entry.path.as_ref() == path)
            {
                entry.expandable = has_children;
            }
            self.nav.directories.insert(path, page);
        }
        self.rebuild_project_rows();
        self.next_project_read(cx);
        cx.notify();
    }

    fn rebuild_project_rows(&mut self) {
        fn append(path: &Arc<Path>, depth: usize, state: &Navigation, rows: &mut Vec<ProjectRow>) {
            if !state.expanded.contains(path.as_ref()) {
                return;
            }
            if let Some(directory) = state.directories.get(path.as_ref()) {
                for entry in &directory.entries {
                    rows.push(ProjectRow {
                        expandable: entry.expandable,
                        path: entry.path.clone(),
                        depth,
                        directory: entry.directory,
                        more: false,
                    });
                    if entry.directory && entry.expandable {
                        append(&entry.path, depth + 1, state, rows);
                    }
                }
                if directory.more {
                    rows.push(ProjectRow {
                        expandable: false,
                        path: path.clone(),
                        depth,
                        directory: false,
                        more: true,
                    });
                }
            }
        }
        let selected = self.nav.project_anchor.clone().or_else(|| {
            self.nav
                .project_rows
                .get(self.nav.project_selected)
                .map(|row| (row.path.clone(), row.more))
        });
        let root = Arc::from(Path::new(""));
        let mut rows = vec![ProjectRow {
            expandable: true,
            path: Arc::clone(&root),
            depth: 0,
            directory: true,
            more: false,
        }];
        append(&root, 1, &self.nav, &mut rows);
        if let Some(index) = selected.and_then(|(path, more)| {
            rows.iter()
                .position(|row| row.path == path && row.more == more)
        }) {
            self.nav.project_selected = index;
            self.nav.project_anchor = None;
        }
        self.nav.project_rows = rows;
        self.nav.project_selected = self
            .nav
            .project_selected
            .min(self.nav.project_rows.len().saturating_sub(1));
    }

    fn project_expandable(&self, row: &ProjectRow) -> bool {
        row.directory
            && row.expandable
            && (!row.path.as_os_str().is_empty()
                || self
                    .nav
                    .directories
                    .get(row.path.as_ref())
                    .is_none_or(|directory| directory.more || !directory.entries.is_empty()))
    }

    fn project_activate(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.nav.project_rows.get(index).cloned() else {
            return;
        };
        self.nav.project_selected = index;
        self.nav.project_anchor = None;
        if row.more {
            let offset = self
                .nav
                .directories
                .get(row.path.as_ref())
                .map_or(0, |page| page.entries.len());
            self.queue_project_directory(row.path.to_path_buf(), offset, cx);
        } else if row.directory {
            if !self.project_expandable(&row) {
                cx.notify();
                return;
            }
            if !self.nav.expanded.remove(row.path.as_ref()) {
                let path = row.path.to_path_buf();
                self.nav.expanded.insert(path.clone());
                self.queue_project_directory(path, 0, cx);
            } else {
                self.nav
                    .directories
                    .retain(|path, _| !path.starts_with(&row.path));
                self.nav
                    .expanded
                    .retain(|path| !path.starts_with(&row.path));
                self.nav
                    .directory_queue
                    .retain(|(path, _)| !path.starts_with(&row.path));
            }
            self.rebuild_project_rows();
        } else {
            self.request(Request::ProjectFile(row.path.to_path_buf()), cx);
        }
        cx.notify();
    }

    fn project_move(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.project_anchor = None;
        self.editors.editor_focus_pending = false;
        self.nav.project_selected = self
            .nav
            .project_selected
            .saturating_add_signed(delta)
            .min(self.nav.project_rows.len().saturating_sub(1));
        self.nav
            .project_scroll
            .scroll_to_item(self.nav.project_selected, ScrollStrategy::Center);
        window.focus(&self.nav.project_focus);
        cx.notify();
    }

    fn project_folder(&mut self, expand: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.editors.editor_focus_pending = false;
        let index = self.nav.project_selected;
        let Some(row) = self.nav.project_rows.get(index).cloned() else {
            return;
        };
        let open = self.nav.expanded.contains(row.path.as_ref());
        if row.directory && self.project_expandable(&row) && open != expand {
            self.project_activate(index, cx);
        } else if expand && row.directory && open {
            if self
                .nav
                .project_rows
                .get(index + 1)
                .is_some_and(|child| child.depth > row.depth)
            {
                self.nav.project_selected = index + 1;
            }
        } else if !expand
            && let Some(parent) = self.nav.project_rows[..index]
                .iter()
                .rposition(|parent| parent.directory && parent.depth < row.depth)
        {
            self.nav.project_selected = parent;
        }
        self.nav
            .project_scroll
            .scroll_to_item(self.nav.project_selected, ScrollStrategy::Center);
        window.focus(&self.nav.project_focus);
        cx.notify();
    }

    pub(super) fn left_panels(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.revisions.visible {
            return self.revision_panel(cx);
        }
        if let Some(comparison) = self
            .comparison
            .as_ref()
            .filter(|_| self.comparison_tools_open)
        {
            return panel()
                .w(px(self.left_width))
                .flex_shrink_0()
                .child(comparison.clone())
                .into_any_element();
        }
        div()
            .w(px(self.left_width))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.commit_panel(cx)),
            )
            .when(self.nav.project_open, |view| {
                view.child(
                    div()
                        .id("project-splitter")
                        .h(px(8.))
                        .flex_shrink_0()
                        .cursor(CursorStyle::ResizeUpDown)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.split = Some(Split::Project);
                                cx.notify();
                            }),
                        ),
                )
                .child(self.project_panel(cx))
            })
            .into_any_element()
    }

    fn project_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        panel()
            .h(px(self.nav.project_height))
            .w_full()
            .flex_shrink_0()
            .child(
                div()
                    .h(px(38.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child("Project")
                    .child(div().flex_1())
                    .child(
                        tool("push-collapse", "Collapse All Project Folders").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.nav.expanded.clear();
                                this.nav.directories.clear();
                                this.nav.directory_queue.clear();
                                this.rebuild_project_rows();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(tool("close", "Hide Project (Alt+1)").on_click(
                        cx.listener(|this, _, window, cx| this.toggle_project(window, cx)),
                    )),
            )
            .child(
                uniform_list(
                    "project-files",
                    self.nav.project_rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|index| {
                                let row = &this.nav.project_rows[index];
                                let diagnostic_path=this.watch_diagnostics.then(|| row.path.clone());
                                let diagnostic_directory=row.directory;
                                let diagnostic_expanded=this.nav.expanded.contains(row.path.as_ref());
                                let name = if row.path.as_os_str().is_empty() {
                                    this.repo.as_ref().map_or(String::new(), Repository::name)
                                } else if row.more {
                                    "Load more…".into()
                                } else {
                                    row.path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into_owned()
                                };
                                div()
                                    .id(("project-row", index))
                                    .w_full()
                                    .h(px(24.))
                                    .relative()
                                    .when_some(diagnostic_path, |view, diagnostic_path| view.child(canvas(move|area,_,_|area,move|area,_,_,_| {
                                        rustgit_client::diagnostic!("PROJECT_ROW index={index} path={diagnostic_path:?} directory={diagnostic_directory} expanded={diagnostic_expanded} x={} y={} width={} height={}",f32::from(area.origin.x),f32::from(area.origin.y),f32::from(area.size.width),f32::from(area.size.height));
                                    }).absolute().inset_0()))
                                    .pl(px(12. + row.depth as f32 * 20.))
                                    .pr(px(8.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .whitespace_nowrap()
                                    .bg(rgb(if this.nav.project_selected == index {
                                        SELECTED
                                    } else {
                                        PANEL
                                    }))
                                    .child(if this.project_expandable(row) {
                                        div()
                                            .id(("project-expand", index))
                                            .child(icon(if this.nav.expanded.contains(row.path.as_ref()) {
                                                "down"
                                            } else {
                                                "right"
                                            }))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                window.focus(&this.nav.project_focus);
                                                this.project_activate(index, cx);
                                            }))
                                            .into_any_element()
                                    } else {
                                        div().w(px(16.)).into_any_element()
                                    })
                                    .child(if row.directory {
                                        icon("folder").into_any_element()
                                    } else {
                                        file_icon(&row.path).into_any_element()
                                    })
                                    .child(
                                        div()
                                            .text_color(rgb(
                                                if this
                                                    .snapshot
                                                    .changes
                                                    .iter()
                                                    .any(|change| change.path == row.path.as_ref())
                                                {
                                                    BLUE
                                                } else {
                                                    TEXT
                                                },
                                            ))
                                            .child(name),
                                    )
                                    .when(row.path.as_os_str().is_empty(), |view| {
                                        view.child(div().text_color(rgb(MUTED)).child(
                                            this.repo.as_ref().map_or(String::new(), |repo| {
                                                repo.root
                                                    .to_string_lossy()
                                                    .replace('/', std::path::MAIN_SEPARATOR_STR)
                                            }),
                                        ))
                                    })
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            if !matches!(event, ClickEvent::Mouse(_)) {
                                                return;
                                            }
                                            window.focus(&this.nav.project_focus);
                                            this.editors.editor_focus_pending=false;
                                            this.nav.project_selected = index;
                                            this.nav.project_anchor = None;
                                            if (event.click_count() == 2 || this.nav.project_rows[index].more)
                                                && !event.modifiers().shift
                                                && !event.modifiers().control
                                            {
                                                this.project_activate(index, cx);
                                            }
                                            cx.notify();
                                        },
                                    ))
                            })
                            .collect()
                    }),
                )
                .w_full()
                .flex_1()
                .min_h_0()
                .track_focus(&self.nav.project_focus)
                .key_context("NavigationMenu")
                .on_action(cx.listener(|this, _: &MenuNext, window, cx| {
                    this.project_move(1, window, cx);
                }))
                .on_action(cx.listener(|this, _: &MenuPrevious, window, cx| {
                    this.project_move(-1, window, cx);
                }))
                .on_action(cx.listener(|this, _: &MenuRight, window, cx| {
                    this.project_folder(true, window, cx)
                }))
                .on_action(cx.listener(|this, _: &MenuLeft, window, cx| {
                    this.project_folder(false, window, cx)
                }))
                .on_action(cx.listener(|this, _: &MenuFirst, window, cx| {
                    this.nav.project_selected = 0;
                    this.project_move(0, window, cx);
                }))
                .on_action(cx.listener(|this, _: &MenuLast, window, cx| {
                    this.nav.project_selected = this.nav.project_rows.len().saturating_sub(1);
                    this.project_move(0, window, cx);
                }))
                .on_action(cx.listener(|this, _: &MenuAccept, _, cx| {
                    this.project_activate(this.nav.project_selected, cx)
                }))
                .with_scrollbar(&self.nav.project_scroll),
            )
            .into_any_element()
    }
}

fn menu_separator() -> Div {
    div().h(px(1.)).my(px(8.)).bg(rgb(0x36383d))
}
fn menu_row(
    index: usize,
    selected: usize,
    label: &str,
    image: &'static str,
    shortcut: &str,
) -> Stateful<Div> {
    div()
        .id(("navigation-action", index))
        .w_full()
        .h(px(24.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(4.))
        .bg(rgb(if selected == index { SELECTED } else { CHROME }))
        .hover(|view| view.bg(rgb(SELECTED)))
        .child(if image.is_empty() {
            div().size(px(16.)).into_any_element()
        } else {
            icon(image).into_any_element()
        })
        .child(label.to_owned())
        .child(div().flex_1())
        .child(div().text_color(rgb(MUTED)).child(shortcut.to_owned()))
}
fn project_avatar(name: &str) -> Div {
    let letters: String = name
        .split(['-', '_', ' '])
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    div()
        .size(px(20.))
        .flex_shrink_0()
        .rounded(px(4.))
        .bg(rgb(0x289caf))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(0xffffff))
        .text_size(px(12.))
        .child(letters)
}
fn form_field(label: &'static str, editor: Entity<Editor>) -> Div {
    div().flex().flex_col().gap(px(5.)).child(label).child(
        div()
            .h(px(30.))
            .px(px(7.))
            .py(px(5.))
            .border_1()
            .border_color(rgb(0x50535a))
            .rounded(px(3.))
            .child(editor),
    )
}

fn anchor_tracker(owner: WeakEntity<Client>, repository: bool) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let _ = owner.update(cx, |client, _| {
                let anchor = point(bounds.left() - px(6.), bounds.bottom() + px(3.));
                if repository {
                    client.nav.repository_anchor = anchor;
                } else {
                    client.nav.branch_anchor = anchor;
                }
                client.nav.viewport_width = window.viewport_size().width;
                client.nav.viewport_height = window.viewport_size().height;
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}
