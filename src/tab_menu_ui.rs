use super::*;

actions!(
    tab_context,
    [Next, Previous, First, Last, Accept, Cancel, Reopen]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", Next, Some("TabContext")),
        KeyBinding::new("up", Previous, Some("TabContext")),
        KeyBinding::new("home", First, Some("TabContext")),
        KeyBinding::new("end", Last, Some("TabContext")),
        KeyBinding::new("enter", Accept, Some("TabContext")),
        KeyBinding::new("escape", Cancel, Some("TabContext")),
        KeyBinding::new("ctrl-shift-t", Reopen, Some("GitClient")),
    ]);
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn context_closing_uses_tab_order_pins_and_the_clicked_tab(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, _| {
                client.editors.order = vec![0, 3, 1, 2];
                client.editors.pinned.insert(3);
                client.comparison_editor_open = true;
                let target = Target::Editor(1);
                assert_eq!(client.close_candidates(target, Op::Close), [target]);
                assert!(client.close_candidates(target, Op::Left).is_empty());
                assert_eq!(
                    client.close_candidates(target, Op::Right),
                    [Target::Editor(2), Target::Comparison]
                );
                assert_eq!(
                    client.close_candidates(target, Op::Others),
                    [Target::Editor(2), Target::Comparison]
                );
                assert_eq!(
                    client.close_candidates(target, Op::Unpinned),
                    [target, Target::Editor(2), Target::Comparison]
                );
                assert_eq!(client.close_candidates(target, Op::All).len(), 4);
            })
            .unwrap();
    }

    #[gpui::test]
    fn closing_unmodified_tabs_keeps_saved_git_changes(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, _| {
                client.editors.order = vec![0, 1, 2, 3, 4];
                for (id, path) in [
                    (1, "clean.rs"),
                    (2, "modified.rs"),
                    (3, "renamed.rs"),
                    (4, "new.rs"),
                ] {
                    client.editors.session.files.insert(
                        id,
                        rustgit_client::editor_session::Source::Working(path.into()),
                    );
                }
                client.snapshot.changes = vec![
                    rustgit_client::git::Change {
                        path: "modified.rs".into(),
                        original_path: None,
                        index: b' ',
                        worktree: b'M',
                    },
                    rustgit_client::git::Change {
                        path: "new-name.rs".into(),
                        original_path: Some("renamed.rs".into()),
                        index: b'R',
                        worktree: b' ',
                    },
                    rustgit_client::git::Change {
                        path: "new.rs".into(),
                        original_path: None,
                        index: b'?',
                        worktree: b'?',
                    },
                ];
                assert_eq!(
                    client.close_candidates(Target::Editor(2), Op::Unmodified),
                    [Target::Editor(1), Target::Editor(4)],
                );
            })
            .unwrap();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Target {
    Editor(u64),
    Group(u64, u64),
    Comparison,
}
impl Target {
    pub(super) fn file_id(self) -> Option<u64> {
        match self {
            Self::Editor(id) | Self::Group(_, id) if id != 0 => Some(id),
            _ => None,
        }
    }

    pub(super) fn group(self) -> u64 {
        match self {
            Self::Group(group, _) => group,
            _ => 0,
        }
    }
}

pub(super) struct Menu {
    target: Target,
    window: AnyWindowHandle,
    position: Point<Pixels>,
    cursor: usize,
    restore: Option<FocusHandle>,
    pointer: Option<Point<Pixels>>,
}
pub(super) enum Closed {
    File(PathBuf),
    Working(WorkingFile),
    Commit(
        String,
        PathBuf,
        Option<rustgit_client::revision_browser::Entry>,
    ),
    Revision(String, PathBuf, rustgit_client::revision_browser::Entry),
    Image(PathBuf, Option<(String, String)>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Close,
    Others,
    All,
    Unpinned,
    Left,
    Right,
    Readonly,
    Unmodified,
    CopyPath,
    CopyRelative,
    SplitRight,
    MoveRight,
    SplitDown,
    MoveDown,
    OpenOpposite,
    MoveOpposite,
    ChangeOrientation,
    Unsplit,
    UnsplitAll,
    NewWindow,
    Configure,
    Pin,
    Reopen,
}
struct Item {
    label: &'static str,
    op: Op,
    enabled: bool,
    separator: bool,
}

impl Client {
    pub(in crate::ui) fn open_tab_context(
        &mut self,
        target: Target,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = None;
        self.editors.editor_focus_pending = false;
        let items = self.tab_menu_items(target);
        let height = px(10.
            + items.len() as f32 * 25.
            + items.iter().filter(|item| item.separator).count() as f32 * 9.);
        self.editors.menu = Some(Menu {
            target,
            window: window.window_handle(),
            position: point(
                position
                    .x
                    .min(window.viewport_size().width - px(286.))
                    .max(px(4.)),
                position
                    .y
                    .min(window.viewport_size().height - height)
                    .max(px(4.)),
            ),
            cursor: 0,
            restore: window.focused(cx),
            pointer: Some(position),
        });
        self.move_tab_menu(1, true, cx);
        window.focus(&self.editors.menu_focus);
        cx.notify();
    }
    fn close_tab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.editors.menu.take()
            && let Some(focus) = menu.restore
        {
            window.focus(&focus);
        }
        cx.notify();
    }
    fn tab_targets(&self) -> Vec<Target> {
        self.editors
            .order
            .iter()
            .copied()
            .filter(|id| *id != 0)
            .map(Target::Editor)
            .chain(self.comparison_editor_open.then_some(Target::Comparison))
            .collect()
    }
    pub(super) fn tab_path(&self, target: Target) -> Option<&Path> {
        let id = target.file_id()?;
        if let Some(source) = self.editors.session.files.get(&id) {
            return Some(source.path());
        }
        if id == COMMIT_PREVIEW_TAB {
            return self.commit_preview.as_ref().map(|tab| tab.path.as_path());
        }
        if id == WORKING_PREVIEW_TAB {
            return self
                .editors
                .working_preview
                .as_ref()
                .map(|tab| tab.path.as_path());
        }
        self.editors
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.version.path.as_path())
            .or_else(|| {
                self.editors
                    .revision_tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| tab.path.as_path())
            })
            .or_else(|| {
                self.editors
                    .file_previews
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| tab.path.as_path())
            })
    }
    pub(super) fn tab_pinned(&self, target: Target) -> bool {
        match target {
            Target::Editor(id) => self.editors.pinned.contains(&id),
            Target::Group(group, id) => self.editors.groups.pinned(group, id),
            Target::Comparison => false,
        }
    }

    fn close_candidates(&self, target: Target, op: Op) -> Vec<Target> {
        let tabs: Vec<_> = match target {
            Target::Group(group, _) => self
                .editors
                .groups
                .ids(group)
                .map(|id| Target::Group(group, id))
                .collect(),
            _ => self.tab_targets(),
        };
        let context = tabs.iter().position(|tab| *tab == target);
        let unmodified =
            (op == Op::Unmodified).then(|| self.unchanged_tab_paths(tabs.iter().copied()));
        tabs.into_iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                if op == Op::Close {
                    return (tab == target).then_some(tab);
                }
                if op != Op::All && self.tab_pinned(tab) {
                    return None;
                }
                let id = tab.file_id();
                let editable = self.editors.tabs.iter().find(|tab| Some(tab.id) == id);
                let close = match op {
                    Op::Others => tab != target,
                    Op::All | Op::Unpinned => true,
                    Op::Left => context.is_some_and(|context| index < context),
                    Op::Right => context.is_some_and(|context| index > context),
                    Op::Readonly => {
                        editable.is_none()
                            && id != Some(WORKING_PREVIEW_TAB)
                            && !matches!(
                                id.and_then(|id| self.editors.session.files.get(&id)),
                                Some(rustgit_client::editor_session::Source::Working(_))
                            )
                    }
                    Op::Unmodified => {
                        !editable.is_some_and(|tab| tab.dirty)
                            && self.working_tab_path(tab).is_none_or(|path| {
                                unmodified
                                    .as_ref()
                                    .is_some_and(|paths| paths.contains(path))
                            })
                    }
                    _ => false,
                };
                close.then_some(tab)
            })
            .collect()
    }

    pub(super) fn unchanged_tab_paths(&self, tabs: impl Iterator<Item = Target>) -> HashSet<&Path> {
        let mut paths: HashSet<_> = tabs.filter_map(|tab| self.working_tab_path(tab)).collect();
        for change in self
            .snapshot
            .changes
            .iter()
            .filter(|change| !change.untracked())
        {
            if paths.is_empty() {
                break;
            }
            paths.remove(change.path.as_path());
            if let Some(original) = change.original_path.as_deref() {
                paths.remove(original);
            }
        }
        paths
    }

    pub(super) fn working_tab_path(&self, tab: Target) -> Option<&Path> {
        let id = tab.file_id()?;
        if matches!(id, WORKING_PREVIEW_TAB | COMMIT_PREVIEW_TAB)
            || self.editors.revision_tabs.iter().any(|tab| tab.id == id)
            || self
                .editors
                .file_previews
                .iter()
                .any(|tab| tab.id == id && tab.revision.is_some())
            || matches!(
                self.editors.session.files.get(&id),
                Some(rustgit_client::editor_session::Source::Revision { .. })
            )
        {
            return None;
        }
        self.tab_path(tab)
    }

    fn tab_menu_items(&self, target: Target) -> Vec<Item> {
        let can_close = !self.has_editor_conflict() && self.editors.pending.is_none();
        let mut items = Vec::new();
        for (label, op) in [
            ("Close", Op::Close),
            ("Close Other Tabs", Op::Others),
            ("Close All Tabs", Op::All),
            ("Close All Unmodified Tabs", Op::Unmodified),
            ("Close All Unpinned", Op::Unpinned),
            ("Close Tabs to the Left", Op::Left),
            ("Close Tabs to the Right", Op::Right),
            ("Close All Read-Only Tabs", Op::Readonly),
        ] {
            items.push(Item {
                label,
                op,
                enabled: can_close && !self.close_candidates(target, op).is_empty(),
                separator: false,
            });
        }
        if self.tab_path(target).is_some() {
            items.push(Item {
                label: "Copy Path/Reference",
                op: Op::CopyPath,
                enabled: self.repo.is_some() && !self.busy,
                separator: true,
            });
            items.push(Item {
                label: "Copy Path from Repository Root",
                op: Op::CopyRelative,
                enabled: true,
                separator: false,
            });
        }
        if self.can_split_tab(target) {
            items.push(Item {
                label: "Split Right",
                op: Op::SplitRight,
                enabled: true,
                separator: true,
            });
            if self.can_move_split_tab(target) {
                items.push(Item {
                    label: "Split and Move Right",
                    op: Op::MoveRight,
                    enabled: true,
                    separator: false,
                });
            }
            items.push(Item {
                label: "Split Down",
                op: Op::SplitDown,
                enabled: true,
                separator: false,
            });
            if self.can_move_split_tab(target) {
                items.push(Item {
                    label: "Split and Move Down",
                    op: Op::MoveDown,
                    enabled: true,
                    separator: false,
                });
            }
            if self.editors.groups.has_splits(target.group()) {
                for (label, op) in [
                    ("Move to Opposite Group", Op::MoveOpposite),
                    ("Open in Opposite Group", Op::OpenOpposite),
                    ("Change Splitter Orientation", Op::ChangeOrientation),
                    ("Unsplit", Op::Unsplit),
                    ("Unsplit All", Op::UnsplitAll),
                ] {
                    if matches!(op, Op::MoveOpposite | Op::OpenOpposite)
                        && !self.editors.groups.has_opposite(target.group())
                    {
                        continue;
                    }
                    items.push(Item {
                        label,
                        op,
                        enabled: true,
                        separator: false,
                    });
                }
            }
        }
        if target.file_id().is_some() {
            items.push(Item {
                label: if self.tab_pinned(target) {
                    "Unpin Tab"
                } else {
                    "Pin Tab"
                },
                op: Op::Pin,
                enabled: true,
                separator: true,
            });
        }
        if self.can_split_tab(target) {
            items.push(Item {
                label: "Open Tab in New Window",
                op: Op::NewWindow,
                enabled: true,
                separator: false,
            });
        }
        items.push(Item {
            label: "Configure Editor Tabs…",
            op: Op::Configure,
            enabled: true,
            separator: false,
        });
        items.push(Item {
            label: "Reopen Closed Tab",
            op: Op::Reopen,
            enabled: !self.editors.reopen.is_empty() && !self.busy,
            separator: true,
        });
        items
    }
    fn move_tab_menu(&mut self, delta: isize, edge: bool, cx: &mut Context<Self>) {
        let Some(menu) = &self.editors.menu else {
            return;
        };
        let items = self.tab_menu_items(menu.target);
        let mut index = if edge {
            if delta > 0 { items.len() - 1 } else { 0 }
        } else {
            menu.cursor
        };
        for _ in 0..items.len() {
            index = (index as isize + delta).rem_euclid(items.len() as isize) as usize;
            if items[index].enabled {
                break;
            }
        }
        if let Some(menu) = &mut self.editors.menu {
            menu.cursor = index;
        }
        cx.notify();
    }
    fn run_tab_op(&mut self, target: Target, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        let position = self
            .editors
            .menu
            .as_ref()
            .map_or(point(px(50.), px(50.)), |menu| menu.position);
        self.close_tab_menu(window, cx);
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("TAB_MENU action={op:?} target={target:?}");
        }
        match op {
            Op::CopyPath => {
                if let Some(path) = self.tab_path(target).map(Path::to_path_buf) {
                    self.request_tab_copy_paths(path, position, window, cx);
                }
            }
            Op::CopyRelative => {
                if let Some(path) = self.tab_path(target) {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        path.to_string_lossy().into_owned(),
                    ));
                }
            }
            Op::SplitRight | Op::MoveRight | Op::SplitDown | Op::MoveDown => self
                .split_editor_group(
                    target,
                    matches!(op, Op::SplitDown | Op::MoveDown),
                    matches!(op, Op::MoveRight | Op::MoveDown),
                    window,
                    cx,
                ),
            Op::MoveOpposite | Op::OpenOpposite => {
                self.opposite_editor_group(target, op == Op::MoveOpposite, window, cx)
            }
            Op::ChangeOrientation => self.change_group_orientation(target, cx),
            Op::Unsplit | Op::UnsplitAll => {
                self.unsplit_editor_groups(target, op == Op::UnsplitAll, window, cx)
            }
            Op::Pin => self.toggle_tab_pin(target, cx),
            Op::NewWindow => self.open_tab_in_new_window(target, false, cx),
            Op::Configure => self.configure_editor_tabs(window, cx),
            Op::Reopen => self.reopen_last_tab(cx),
            _ => {
                let mut targets = self.close_candidates(target, op);
                if let Some(index) = targets.iter().position(|target| match *target {
                    Target::Editor(id) => self.editor_active(id),
                    Target::Group(group, id) => self.group_tab_selected(group, id),
                    Target::Comparison => self.comparison_active,
                }) {
                    let active = targets.remove(index);
                    targets.push(active);
                }
                for target in targets {
                    match target {
                        Target::Editor(COMMIT_PREVIEW_TAB) => self.close_commit_preview(cx),
                        Target::Editor(id) => self.close_editor_tab(id, cx),
                        Target::Group(group, id) => self.close_group_tab(group, id, window, cx),
                        Target::Comparison => self.close_working_comparison_editor(window, cx),
                    }
                }
            }
        }
        cx.notify();
    }
    pub(super) fn remember_closed_tab(&mut self, id: u64) {
        self.editors.recent_tabs.retain(|&tab| tab != id);
        let closed = if let Some(source) = self.editors.session.files.get(&id) {
            Some(match source {
                rustgit_client::editor_session::Source::Working(path) => Closed::File(path.clone()),
                rustgit_client::editor_session::Source::Revision {
                    path,
                    revision,
                    entry,
                } => Closed::Revision(revision.clone(), path.clone(), entry.clone()),
            })
        } else if id == COMMIT_PREVIEW_TAB {
            self.commit_preview
                .as_ref()
                .map(|tab| Closed::Commit(tab.id.clone(), tab.path.clone(), tab.local.clone()))
        } else if id == WORKING_PREVIEW_TAB {
            self.editors.working_preview.clone().map(Closed::Working)
        } else if let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id) {
            Some(Closed::File(tab.version.path.clone()))
        } else if let Some(tab) = self.editors.revision_tabs.iter().find(|tab| tab.id == id) {
            Some(Closed::Revision(
                tab.revision.clone(),
                tab.path.clone(),
                tab.source.clone(),
            ))
        } else {
            self.editors
                .file_previews
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| Closed::Image(tab.path.clone(), tab.revision.clone()))
        };
        if let Some(closed) = closed {
            if self.editors.reopen.len() == 16 {
                self.editors.reopen.pop_front();
            }
            self.editors.reopen.push_back(closed);
        }
    }
    pub(in crate::ui) fn reopen_last_tab(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.has_editor_conflict() || self.editors.pending.is_some() {
            return;
        }
        if let Some(closed) = self.editors.reopen.pop_back() {
            match closed {
                Closed::File(path) => self.request(Request::ProjectFile(path), cx),
                Closed::Working(file) => self.open_working_preview(file, cx),
                Closed::Commit(id, path, local) => self.open_revision_diff(id, path, local, cx),
                Closed::Image(path, None) => self.open_project_image(path, cx),
                Closed::Image(path, Some((revision, oid))) => {
                    self.open_revision_image(path, revision, oid, cx)
                }
                Closed::Revision(revision, path, entry) => {
                    if !self.activate_revision_file(&revision, &path, cx)
                        && let Some(repo) = self.repo.clone()
                    {
                        self.load_revision_file(repo, revision, path, entry, cx);
                    }
                }
            }
        }
    }
    pub(in crate::ui) fn tab_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(menu) = self
            .editors
            .menu
            .as_ref()
            .filter(|menu| menu.window == window.window_handle())
        else {
            return div().into_any_element();
        };
        let target = menu.target;
        div()
            .id("editor-tab-context")
            .absolute()
            .left(menu.position.x)
            .top(menu.position.y)
            .w(px(280.))
            .p(px(5.))
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(7.))
            .shadow_lg()
            .occlude()
            .track_focus(&self.editors.menu_focus)
            .key_context("TabContext")
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_tab_menu(window, cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_tab_menu(1, false, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.move_tab_menu(-1, false, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.move_tab_menu(1, true, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.move_tab_menu(-1, true, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_tab_menu(window, cx)))
            .on_action(cx.listener(|this, _: &Accept, window, cx| {
                if let Some(menu) = &this.editors.menu
                    && let Some(item) = this.tab_menu_items(menu.target).get(menu.cursor)
                    && item.enabled
                {
                    this.run_tab_op(menu.target, item.op, window, cx);
                }
            }))
            .children(
                self.tab_menu_items(target)
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| {
                        div()
                            .flex()
                            .flex_col()
                            .when(item.separator, |view| {
                                view.child(div().h(px(1.)).my(px(4.)).bg(rgb(0x393b40)))
                            })
                            .child(
                                div()
                                    .id(("tab-menu-item", index))
                                    .h(px(25.))
                                    .px(px(7.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .rounded(px(4.))
                                    .when(!item.enabled, |view| view.opacity(0.4))
                                    .when(item.enabled && menu.cursor == index, |view| {
                                        view.bg(rgb(SELECTED))
                                    })
                                    .child(div().w(px(14.)).when(
                                        item.op == Op::Pin && self.tab_pinned(target),
                                        |view| view.child(icon("pin-tab")),
                                    ))
                                    .child(item.label)
                                    .child(div().flex_1())
                                    .when(item.op == Op::Reopen, |view| {
                                        view.child(
                                            div().text_color(rgb(MUTED)).child("Ctrl+Shift+T"),
                                        )
                                    })
                                    .on_mouse_move(cx.listener(
                                        move |this, event: &MouseMoveEvent, _, cx| {
                                            if let Some(menu) = &mut this.editors.menu
                                                && menu.pointer != Some(event.position)
                                            {
                                                menu.pointer = Some(event.position);
                                                if item.enabled {
                                                    menu.cursor = index;
                                                    cx.notify();
                                                }
                                            }
                                        },
                                    ))
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            if item.enabled && matches!(event, ClickEvent::Mouse(_))
                                            {
                                                cx.stop_propagation();
                                                this.run_tab_op(target, item.op, window, cx);
                                            }
                                        },
                                    )),
                            )
                    }),
            )
            .into_any_element()
    }
    pub(in crate::ui) fn tab_reopen_key(
        &mut self,
        _: &Reopen,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reopen_last_tab(cx);
    }
}
