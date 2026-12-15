use super::*;
use rustgit_client::{
    cancellation::Cancellation,
    revision_browser::{Entry, Kind as EntryKind},
};
use std::{collections::HashMap, path::Path};

const ENTRY_LIMIT: usize = 12_000;
const DEPTH_LIMIT: usize = 64;
const MEMORY_LIMIT: usize = 8 * 1024 * 1024;

actions!(
    revision,
    [
        Up,
        Down,
        First,
        Last,
        Parent,
        Child,
        OpenEntry,
        CompareLocal,
        Dismiss
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    let context = Some("RevisionTree");
    cx.bind_keys([
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("home", First, context),
        KeyBinding::new("end", Last, context),
        KeyBinding::new("left", Parent, context),
        KeyBinding::new("right", Child, context),
        KeyBinding::new("enter", OpenEntry, context),
        KeyBinding::new("f4", OpenEntry, context),
        KeyBinding::new("ctrl-d", CompareLocal, context),
        KeyBinding::new("escape", Dismiss, context),
    ]);
}

fn retained_bytes(path: &Path, entries: &[Entry]) -> usize {
    path.as_os_str().len()
        + entries
            .iter()
            .map(|entry| {
                path.as_os_str().len()
                    + 2 * (entry.name.as_os_str().len() + entry.oid.len())
                    + std::mem::size_of::<Entry>()
                    + std::mem::size_of::<Row>()
            })
            .sum::<usize>()
}

struct Read {
    cancel: Cancellation,
    _task: Task<()>,
}

impl Drop for Read {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Tree {
    revision: String,
    directories: HashMap<PathBuf, Vec<Entry>>,
    selected: PathBuf,
    root_collapsed: bool,
}

struct Row {
    path: PathBuf,
    entry: Option<Entry>,
    depth: usize,
}

impl Row {
    fn directory(&self) -> bool {
        self.entry
            .as_ref()
            .is_none_or(|entry| entry.kind == EntryKind::Directory)
    }
}

pub(super) struct State {
    pub(super) visible: bool,
    tabs: Vec<Tree>,
    active: usize,
    rows: Vec<Row>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    tab_scroll: ScrollHandle,
    focus: FocusHandle,
    tree_read: Option<Read>,
    file_read: Option<Read>,
    error: Option<String>,
    menu: Option<Point<Pixels>>,
}

impl State {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            visible: false,
            tabs: Vec::new(),
            active: 0,
            rows: Vec::new(),
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            tab_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            tree_read: None,
            file_read: None,
            error: None,
            menu: None,
        }
    }

    pub(super) fn has_tabs(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub(super) fn hide(&mut self) {
        self.visible = false;
        self.rows = Vec::new();
        self.menu = None;
        self.tree_read.take();
        self.file_read.take();
    }

    fn rebuild(&mut self) {
        fn add_children(tree: &Tree, path: &Path, depth: usize, rows: &mut Vec<Row>) {
            let Some(entries) = tree.directories.get(path) else {
                return;
            };
            for entry in entries {
                let path = path.join(&entry.name);
                if entry.kind == EntryKind::Directory {
                    rows.push(Row {
                        path: path.clone(),
                        entry: Some(entry.clone()),
                        depth,
                    });
                    if depth < DEPTH_LIMIT {
                        add_children(tree, &path, depth + 1, rows);
                    }
                } else {
                    rows.push(Row {
                        path,
                        entry: Some(entry.clone()),
                        depth,
                    });
                }
            }
        }
        self.rows.clear();
        if let Some(tree) = self.tabs.get(self.active) {
            self.rows.push(Row {
                path: PathBuf::new(),
                entry: None,
                depth: 0,
            });
            add_children(tree, Path::new(""), 1, &mut self.rows);
            self.cursor = self
                .rows
                .iter()
                .position(|row| row.path == tree.selected)
                .unwrap_or(0);
        }
    }

    fn expanded(&self, path: &Path) -> bool {
        self.tabs[self.active].directories.contains_key(path)
    }

    fn select_row(&mut self, index: usize) {
        if let Some(row) = self.rows.get(index) {
            self.cursor = index;
            self.tabs[self.active].selected.clone_from(&row.path);
        }
    }
}

impl Client {
    pub(super) fn browse_revision(
        &mut self,
        revision: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = if let Some(index) = self
            .revisions
            .tabs
            .iter()
            .position(|tree| tree.revision == revision)
        {
            index
        } else {
            if self.revisions.tabs.len() == 24 {
                self.report_push_error("Close a revision tab before opening another.".into(), cx);
                return;
            }
            self.revisions.tabs.push(Tree {
                revision,
                directories: HashMap::new(),
                selected: PathBuf::new(),
                root_collapsed: false,
            });
            self.revisions.tabs.len() - 1
        };
        self.select_revision(index, window, cx);
    }

    fn select_revision(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.revisions;
        if index >= state.tabs.len() {
            return;
        }
        if state.active != index {
            state.tree_read.take();
            state.file_read.take();
            state.error = None;
            state.scroll = UniformListScrollHandle::new();
            state.cursor = 0;
        }
        state.active = index;
        state.tab_scroll.scroll_to_item(index);
        state.visible = true;
        state.menu = None;
        self.comparison_tools_open = false;
        state.rebuild();
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "REVISION active commit={} tabs={} selected={:?}",
                state.tabs[index].revision,
                state.tabs.len(),
                state.tabs[index].selected,
            );
        }
        window.focus(&state.focus);
        state
            .scroll
            .scroll_to_item(state.cursor, ScrollStrategy::Center);
        if state.tree_read.is_none()
            && !state.tabs[index].root_collapsed
            && !state.expanded(Path::new(""))
        {
            self.load_revision_directory(0, cx);
        }
        cx.notify();
    }

    fn close_revision(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.revisions;
        if index >= state.tabs.len() {
            return;
        }
        state.tabs.remove(index);
        if state.tabs.is_empty() {
            *state = State::new(cx);
            window.focus(&self.focus);
        } else if state.active == index {
            state.tree_read.take();
            state.file_read.take();
            state.rows.clear();
            state.scroll = UniformListScrollHandle::new();
            state.error = None;
            self.select_revision(index.min(self.revisions.tabs.len() - 1), window, cx);
        } else if index < state.active {
            state.active -= 1;
        }
        cx.notify();
    }

    fn load_revision_directory(&mut self, index: usize, cx: &mut Context<Self>) {
        let state = &mut self.revisions;
        let Some((repo, row)) = self.repo.clone().zip(state.rows.get(index)) else {
            return;
        };
        if !row.directory() || row.depth >= DEPTH_LIMIT || state.expanded(&row.path) {
            return;
        }
        let path = row.path.clone();
        let commit = state.tabs[state.active].revision.clone();
        let oid = row
            .entry
            .as_ref()
            .map_or_else(|| commit.clone(), |entry| entry.oid.clone());
        state.error = None;
        state.tree_read.take();
        let cancel = Cancellation::new();
        let scope = cancel.clone();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| repo.revision_entries(&oid)) });
        state.tree_read = Some(Read {
            cancel,
            _task: cx.spawn(async move |owner, cx| {
                let result = task.await;
                let _ = owner.update(cx, |this, cx| {
                    let state = &mut this.revisions;
                    state.tree_read.take();
                    let (loaded, bytes) = state
                        .tabs
                        .iter()
                        .flat_map(|tree| &tree.directories)
                        .fold((0, 0), |(count, bytes), (path, entries)| {
                            (count + entries.len(), bytes + retained_bytes(path, entries))
                        });
                    let tree = &mut state.tabs[state.active];
                    match result {
                        Ok(entries)
                            if loaded + entries.len() <= ENTRY_LIMIT
                                && bytes + retained_bytes(&path, &entries) <= MEMORY_LIMIT =>
                        {
                            if this.watch_diagnostics {
                                rustgit_client::diagnostic!(
                                    "REVISION tree commit={commit} path={path:?} entries={}",
                                    entries.len()
                                );
                            }
                            if path.as_os_str().is_empty() {
                                tree.root_collapsed = false;
                            }
                            tree.directories.insert(path, entries);
                            state.rebuild();
                        }
                        Ok(_) => {
                            state.error = Some(
                                "Collapse a folder or close a revision tab to free space.".into(),
                            )
                        }
                        Err(error) => state.error = Some(error.to_string()),
                    }
                    cx.notify();
                });
            }),
        });
        cx.notify();
    }

    fn toggle_revision_directory(&mut self, index: usize, cx: &mut Context<Self>) {
        let state = &mut self.revisions;
        let Some(row) = state.rows.get(index).filter(|row| row.directory()) else {
            return;
        };
        let path = row.path.clone();
        if let Some(entries) = state.tabs[state.active].directories.get(&path) {
            if entries.is_empty() {
                return;
            }
            state.tree_read.take();
            if path.as_os_str().is_empty() {
                state.tabs[state.active].root_collapsed = true;
            }
            state.tabs[state.active]
                .directories
                .retain(|directory, _| !directory.starts_with(&path));
            state.error = None;
            state.rebuild();
            cx.notify();
        } else {
            self.load_revision_directory(index, cx);
        }
    }

    fn revision_file(&mut self, compare: bool, cx: &mut Context<Self>) {
        let state = &mut self.revisions;
        state.menu = None;
        let Some((repo, row)) = self.repo.clone().zip(state.rows.get(state.cursor)) else {
            return;
        };
        let Some(entry) = row
            .entry
            .as_ref()
            .filter(|entry| entry.kind != EntryKind::Directory)
            .cloned()
        else {
            return;
        };
        let path = row.path.clone();
        let commit = state.tabs[state.active].revision.clone();
        state.file_read.take();
        state.error = None;
        if compare {
            self.open_revision_diff(commit, path, Some(entry), cx);
            return;
        }
        if entry.kind == EntryKind::File && image_preview_ui::supports(&path) {
            self.open_revision_image(path, commit, entry.oid, cx);
            return;
        }
        if self.activate_revision_file(&commit, &path, cx) {
            return;
        }
        self.load_revision_file(repo, commit, path, entry, cx);
    }

    pub(super) fn load_revision_file(
        &mut self,
        repo: Repository,
        commit: String,
        path: PathBuf,
        entry: Entry,
        cx: &mut Context<Self>,
    ) {
        self.revisions.file_read.take();
        let source = entry.clone();
        let cancel = Cancellation::new();
        let scope = cancel.clone();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| repo.revision_text(&entry)) });
        self.revisions.file_read = Some(Read {
            cancel,
            _task: cx.spawn(async move |owner, cx| {
                let result = task.await;
                let _ = owner.update(cx, |this, cx| {
                    this.revisions.file_read.take();
                    match result {
                        Ok(text) => this.open_revision_file(commit, path, text, source, cx),
                        Err(error) => this.revisions.error = Some(error.to_string()),
                    }
                    cx.notify();
                });
            }),
        });
        cx.notify();
    }

    fn revision_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let state = &mut self.revisions;
        let previous = state.cursor;
        if state.rows.is_empty() {
            return;
        }
        match key {
            "up" => state.select_row(previous.saturating_sub(1)),
            "down" => state.select_row((previous + 1).min(state.rows.len() - 1)),
            "home" => state.select_row(0),
            "end" => state.select_row(state.rows.len() - 1),
            "open" => {
                if state.rows[previous].directory() {
                    self.toggle_revision_directory(previous, cx);
                } else {
                    self.revision_file(false, cx);
                }
            }
            "compare" => self.revision_file(true, cx),
            "right" if state.rows[previous].directory() => {
                if !state.expanded(&state.rows[previous].path) {
                    self.load_revision_directory(previous, cx);
                } else if state
                    .rows
                    .get(previous + 1)
                    .is_some_and(|row| row.depth > state.rows[previous].depth)
                {
                    state.select_row(previous + 1);
                }
            }
            "left" => {
                let row = &state.rows[previous];
                if row.directory() && state.expanded(&row.path) {
                    self.toggle_revision_directory(previous, cx);
                } else if let Some(parent) = row.path.parent()
                    && let Some(index) = state.rows[..previous]
                        .iter()
                        .rposition(|row| row.path == parent)
                {
                    state.select_row(index);
                }
            }
            _ => return,
        }
        let state = &self.revisions;
        if state.cursor != previous {
            state
                .scroll
                .scroll_to_item(state.cursor, ScrollStrategy::Top);
        }
        cx.notify();
    }

    pub(super) fn revision_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        tool("folder", "Repositories")
            .size(px(32.))
            .when(self.revisions.visible, |view| view.bg(rgb(0x3574f0)))
            .on_click(cx.listener(|this, _, window, cx| {
                if this.revisions.visible {
                    this.revisions.hide();
                    window.focus(&this.focus);
                    cx.notify();
                } else {
                    this.select_revision(this.revisions.active, window, cx);
                }
            }))
            .into_any_element()
    }

    pub(super) fn revision_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.revisions;
        let name = self
            .repo
            .as_ref()
            .map_or_else(String::new, |repo| repo.name());
        panel()
            .w(px(self.left_width))
            .min_h_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .track_focus(&state.focus)
            .key_context("RevisionTree")
            .on_action(cx.listener(|this, _: &Up, _, cx| this.revision_key("up", cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.revision_key("down", cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.revision_key("home", cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.revision_key("end", cx)))
            .on_action(cx.listener(|this, _: &Parent, _, cx| this.revision_key("left", cx)))
            .on_action(cx.listener(|this, _: &Child, _, cx| this.revision_key("right", cx)))
            .on_action(cx.listener(|this, _: &OpenEntry, _, cx| this.revision_key("open", cx)))
            .on_action(
                cx.listener(|this, _: &CompareLocal, _, cx| this.revision_key("compare", cx)),
            )
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                if this.revisions.menu.take().is_none() {
                    window.focus(&this.focus);
                }
                cx.notify();
            }))
            .child(
                div()
                    .h(px(37.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.))
                    .child("Repositories")
                    .child(tool("close", "Hide Repositories").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.revisions.hide();
                            window.focus(&this.focus);
                            cx.notify();
                        },
                    ))),
            )
            .child(
                crate::scrollbar::viewport(
                    div()
                        .id("revision-tabs")
                        .size_full()
                        .overflow_x_scroll()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .px(px(6.))
                        .children(state.tabs.iter().enumerate().map(|(index, tree)| {
                            div()
                                .id(("revision-tab", index))
                                .h(px(24.))
                                .max_w(px((self.left_width - 12.).max(120.)))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .px(px(5.))
                                .rounded(px(4.))
                                .when(index == state.active, |d| d.bg(rgb(CHROME)))
                                .child(div().min_w_0().text_ellipsis().child(name.clone()))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(format!("at {}", &tree.revision[..8])),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_revision(index, window, cx)
                                }))
                                .child(
                                    div()
                                        .id(("close-revision", index))
                                        .p(px(2.))
                                        .rounded(px(3.))
                                        .hover(|d| d.bg(rgb(0x393b40)))
                                        .child(icon("close").size(px(12.)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.close_revision(index, window, cx);
                                        })),
                                )
                        })),
                    &state.tab_scroll,
                    "revision-tabs-scrollbar",
                    Axis::Horizontal,
                )
                .h(px(30.))
                .flex_shrink_0(),
            )
            .when(
                state.tree_read.is_some() || state.file_read.is_some(),
                |d| d.child(div().px(px(10.)).text_color(rgb(MUTED)).child("Loading…")),
            )
            .when_some(state.error.as_ref(), |d, error| {
                d.child(
                    div()
                        .px(px(10.))
                        .text_color(rgb(MUTED))
                        .child(error.clone()),
                )
            })
            .child(crate::scrollbar::list_view(
                uniform_list(
                    "revision-tree",
                    state.rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|index| this.revision_row(index, cx)).collect()
                    }),
                ),
                &state.scroll,
            ))
            .into_any_element()
    }

    fn revision_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.revisions;
        let row = &state.rows[index];
        let directory = row.directory();
        let name = row.entry.as_ref().map_or_else(
            || {
                self.repo
                    .as_ref()
                    .map_or_else(String::new, |repo| repo.name())
            },
            |entry| entry.name.to_string_lossy().into_owned(),
        );
        let arrow = directory
            && state.tabs[state.active]
                .directories
                .get(&row.path)
                .is_none_or(|entries| !entries.is_empty())
            && row.depth < DEPTH_LIMIT;
        div()
            .id(("revision-row", index))
            .h(px(24.))
            .flex()
            .items_center()
            .pl(px(8. + 16. * row.depth as f32))
            .pr(px(8.))
            .gap(px(5.))
            .when(index == state.cursor, |d| d.bg(rgb(SELECTED)))
            .child(div().w(px(14.)).flex_shrink_0().when(arrow, |d| {
                d.child(
                    icon(if state.expanded(&row.path) {
                        "down"
                    } else {
                        "right"
                    })
                    .size(px(12.)),
                )
            }))
            .child(if directory {
                icon("folder")
            } else {
                file_icon(&row.path)
            })
            .child(div().min_w_0().text_ellipsis().child(name))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.revisions.select_row(index);
                window.focus(&this.revisions.focus);
                if directory {
                    this.toggle_revision_directory(index, cx);
                } else if event.click_count() == 2 {
                    this.revision_file(false, cx);
                }
                cx.notify();
            }))
            .when(!directory, |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.revisions.select_row(index);
                        this.revisions.menu = Some(event.position);
                        window.focus(&this.revisions.focus);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            })
            .into_any_element()
    }

    pub(super) fn revision_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(position) = self.revisions.menu else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        div()
            .id("revision-context-menu")
            .absolute()
            .left(position.x.min(viewport.width - px(214.)).max(px(0.)))
            .top(position.y.min(viewport.height - px(62.)).max(px(0.)))
            .w(px(210.))
            .p(px(4.))
            .occlude()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(CHROME))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.revisions.menu = None;
                cx.notify();
            }))
            .children(
                [
                    ("Jump to Source", "F4", false),
                    ("Compare with Local", "Ctrl+D", true),
                ]
                .map(|(label, shortcut, compare)| {
                    div()
                        .id(label)
                        .h(px(24.))
                        .px(px(7.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded(px(4.))
                        .hover(|d| d.bg(rgb(SELECTED)))
                        .child(label)
                        .child(div().text_color(rgb(MUTED)).child(shortcut))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.revision_file(compare, cx)),
                        )
                }),
            )
            .into_any_element()
    }
}
