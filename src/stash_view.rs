use super::*;
use rustgit_client::shelf::{Shelf, State};
use rustgit_client::stash::{Phase, Stash};

actions!(
    stash_tree,
    [
        Next,
        Previous,
        Preview,
        Remove,
        ContextMenu,
        MenuNext,
        MenuPrevious,
        MenuAccept,
        MenuCancel,
        MenuFirst,
        MenuLast
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", Next, Some("StashesTree")),
        KeyBinding::new("up", Previous, Some("StashesTree")),
        KeyBinding::new("enter", Preview, Some("StashesTree")),
        KeyBinding::new("ctrl-d", Preview, Some("StashesTree")),
        KeyBinding::new("delete", Remove, Some("StashesTree")),
        KeyBinding::new("shift-f10", ContextMenu, Some("StashesTree")),
        KeyBinding::new("menu", ContextMenu, Some("StashesTree")),
        KeyBinding::new("down", MenuNext, Some("SavedMenu")),
        KeyBinding::new("up", MenuPrevious, Some("SavedMenu")),
        KeyBinding::new("enter", MenuAccept, Some("SavedMenu")),
        KeyBinding::new("escape", MenuCancel, Some("SavedMenu")),
        KeyBinding::new("home", MenuFirst, Some("SavedMenu")),
        KeyBinding::new("end", MenuLast, Some("SavedMenu")),
    ]);
}

pub(super) enum Row {
    Stash(usize),
    File(usize),
}

#[derive(Clone, Copy)]
enum Operation {
    Apply,
    Pop,
    Preview,
    Rename,
    Delete,
    Restore,
    Unstash,
    Clear,
}

impl Client {
    pub(super) fn refresh_saved(&mut self, cx: &mut Context<Self>) {
        self.request(
            if self.shelf_tab {
                Request::Shelves
            } else {
                Request::Stashes
            },
            cx,
        );
    }

    pub(super) fn shelve_checked(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.repo.is_none() {
            return;
        }
        let changes: Vec<_> = self
            .snapshot
            .changes
            .iter()
            .filter(|change| self.checked.contains(&change.path))
            .cloned()
            .collect();
        if changes.is_empty() {
            return;
        }
        self.request(
            Request::Shelve {
                changes,
                message: self.message.read(cx).text_owned(),
                expected_branch: self.snapshot.branch.clone(),
            },
            cx,
        );
    }

    pub(super) fn open_shelves(&mut self, cx: &mut Context<Self>) {
        if self.repo.is_none() || self.busy {
            return;
        }
        self.popup = None;
        self.saved_menu = None;
        self.shelf_tab = true;
        self.stash_tab = false;
        self.stash_selected = None;
        self.stash_selected_key = None;
        self.stash_files.clear();
        self.stashes.clear();
        self.stash_pending_file = None;
        self.diff_open = false;
        self.working_diff = None;
        self.diff.update(cx, |view, cx| view.clear(cx));
        self.refresh_saved(cx);
        cx.notify();
    }

    pub(super) fn receive_shelves(&mut self, shelves: Vec<Shelf>, cx: &mut Context<Self>) {
        self.shelves = shelves;
        let stashes = self
            .shelves
            .iter()
            .filter(|shelf| {
                shelf.state == State::Active
                    || shelf.state == State::Applied && self.shelf_show_applied
                    || shelf.state.deleted() && self.shelf_show_deleted
            })
            .map(|shelf| Stash {
                id: shelf.oid.clone(),
                selector: shelf.id.clone(),
                message: if shelf.state.deleted() {
                    format!("Recently Deleted: {}", shelf.message)
                } else if shelf.state == State::Applied {
                    format!("Already Unshelved: {}", shelf.message)
                } else {
                    shelf.message.clone()
                },
                timestamp: shelf.timestamp,
            })
            .collect();
        self.receive_stashes(stashes, cx);
    }

    fn selected_shelf(&self) -> Option<Shelf> {
        self.shelves
            .iter()
            .find(|shelf| {
                self.stash_selected.as_ref() == Some(&shelf.oid)
                    && self
                        .stash_selected_key
                        .as_ref()
                        .is_none_or(|key| key == &shelf.id)
            })
            .cloned()
    }

    fn selected_stash(&self) -> Option<Stash> {
        self.stashes
            .iter()
            .find(|stash| {
                self.stash_selected.as_ref() == Some(&stash.id)
                    && self
                        .stash_selected_key
                        .as_ref()
                        .is_none_or(|key| key == &stash.selector)
            })
            .cloned()
    }

    fn saved_operations(&self) -> Vec<(&'static str, Operation, bool)> {
        if !self.shelf_tab {
            let selected = self.selected_stash();
            let active = !self.busy && selected.is_some();
            let interrupted = self.snapshot.saved_updates.iter().any(|entry| {
                self.stash_selected.as_ref() == Some(&entry.id) && entry.phase != Phase::Ready
            });
            return vec![
                ("Apply", Operation::Apply, active && !interrupted),
                ("Pop", Operation::Pop, active && !interrupted),
                ("Unstash…", Operation::Unstash, active && !interrupted),
                (
                    "Drop",
                    Operation::Delete,
                    active && selected.is_some_and(|entry| !entry.selector.is_empty()),
                ),
                (
                    "Clear",
                    Operation::Clear,
                    !self.busy && self.stashes.iter().any(|entry| !entry.selector.is_empty()),
                ),
                ("Show Diff", Operation::Preview, active),
            ];
        }
        let active = !self.busy && self.selected_shelf().is_some();
        let deleted = self
            .selected_shelf()
            .is_some_and(|shelf| shelf.state.deleted());
        vec![
            ("Apply", Operation::Apply, active && !deleted),
            ("Pop", Operation::Pop, active && !deleted),
            ("Show Diff", Operation::Preview, active),
            ("Rename…", Operation::Rename, active),
            ("Delete", Operation::Delete, active && !deleted),
            ("Restore", Operation::Restore, active && deleted),
        ]
    }

    fn saved_operation(
        &mut self,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shelf_tab {
            if self.busy {
                return;
            }
            match operation {
                Operation::Apply | Operation::Pop => {
                    self.restore_selected_stash(matches!(operation, Operation::Pop), false, cx)
                }
                Operation::Preview => self.preview_stash(cx),
                Operation::Unstash => self.open_unstash(window, cx),
                Operation::Delete | Operation::Clear => {
                    let Some(repo) = &self.repo else {
                        return;
                    };
                    let selected = if matches!(operation, Operation::Delete) {
                        let Some(entry) = self
                            .selected_stash()
                            .filter(|entry| !entry.selector.is_empty())
                        else {
                            return;
                        };
                        Some(entry)
                    } else {
                        None
                    };
                    let entries = self
                        .stashes
                        .iter()
                        .filter(|entry| !entry.selector.is_empty())
                        .cloned()
                        .collect();
                    match rustgit_client::stash::Removal::new(repo.root.clone(), entries, selected)
                    {
                        Ok(removal) => self.open_saved_dialog(
                            saved_dialog::Mode::RemoveStashes(removal),
                            window,
                            cx,
                        ),
                        Err(error) => self.report_push_error(error.to_string(), cx),
                    }
                }
                _ => {}
            }
            return;
        }
        let Some(shelf) = self.selected_shelf().filter(|_| !self.busy) else {
            return;
        };
        match operation {
            Operation::Apply | Operation::Pop if !shelf.state.deleted() => self.request(
                Request::ApplyShelf(
                    shelf,
                    matches!(operation, Operation::Pop),
                    self.snapshot.branch.clone(),
                ),
                cx,
            ),
            Operation::Preview => self.preview_stash(cx),
            Operation::Rename => {
                self.open_saved_dialog(saved_dialog::Mode::Rename(shelf), window, cx)
            }
            Operation::Delete if !shelf.state.deleted() => {
                self.open_saved_dialog(saved_dialog::Mode::Delete(shelf), window, cx)
            }
            Operation::Restore if shelf.state.deleted() => {
                self.request(Request::RestoreShelf(shelf), cx)
            }
            _ => {}
        }
    }

    fn open_saved_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shelf_tab && !self.stash_tab {
            return;
        }
        self.saved_menu = Some(point(
            position
                .x
                .max(px(8.))
                .min(px((self.left_width - 225.).max(8.))),
            position
                .y
                .max(px(45.))
                .min(window.viewport_size().height - px(205.)),
        ));
        self.saved_menu_cursor = self
            .saved_operations()
            .iter()
            .position(|(_, _, enabled)| *enabled)
            .unwrap_or(0);
        self.saved_menu_pointer = Some(window.mouse_position());
        window.focus(&self.saved_menu_focus);
        cx.notify();
    }

    fn saved_context(&self, position: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("saved-context")
            .absolute()
            .left(position.x)
            .top(position.y)
            .w(px(220.))
            .p(px(5.))
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(7.))
            .shadow_lg()
            .occlude()
            .track_focus(&self.saved_menu_focus)
            .key_context("SavedMenu")
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.saved_menu = None;
                window.focus(&this.stash_focus);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &MenuNext, _, cx| {
                this.move_saved_menu(1, cx);
            }))
            .on_action(cx.listener(|this, _: &MenuPrevious, _, cx| {
                this.move_saved_menu(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &MenuFirst, _, cx| {
                this.saved_menu_cursor = this
                    .saved_operations()
                    .iter()
                    .position(|(_, _, enabled)| *enabled)
                    .unwrap_or(0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &MenuLast, _, cx| {
                this.saved_menu_cursor = this
                    .saved_operations()
                    .iter()
                    .rposition(|(_, _, enabled)| *enabled)
                    .unwrap_or(0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &MenuCancel, window, cx| {
                this.saved_menu = None;
                window.focus(&this.stash_focus);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &MenuAccept, window, cx| {
                let (_, operation, enabled) = this.saved_operations()[this.saved_menu_cursor];
                if enabled {
                    this.saved_menu = None;
                    window.focus(&this.stash_focus);
                    this.saved_operation(operation, window, cx);
                }
            }))
            .children(self.saved_operations().into_iter().enumerate().map(
                |(index, (label, operation, enabled))| {
                    div()
                        .id(index)
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(4.))
                        .when(self.saved_menu_cursor == index, |view| {
                            view.bg(rgb(SELECTED))
                        })
                        .when(!enabled, |view| view.opacity(0.4))
                        .child(label)
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                            if this.saved_menu_pointer != Some(event.position) {
                                this.saved_menu_pointer = Some(event.position);
                                if enabled && this.saved_menu_cursor != index {
                                    this.saved_menu_cursor = index;
                                    cx.notify();
                                }
                            }
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if enabled {
                                this.saved_menu = None;
                                window.focus(&this.stash_focus);
                                this.saved_operation(operation, window, cx);
                                cx.notify();
                            }
                        }))
                },
            ))
            .into_any_element()
    }

    fn move_saved_menu(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.saved_operations();
        for step in 1..=items.len() {
            let index = (self.saved_menu_cursor as isize + delta * step as isize)
                .rem_euclid(items.len() as isize) as usize;
            if items[index].2 {
                self.saved_menu_cursor = index;
                break;
            }
        }
        cx.notify();
    }

    pub(super) fn stash_tabs(&self, cx: &mut Context<Self>) -> Div {
        let tab = |label: &'static str, selected: bool| {
            div()
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .when(selected, |view| {
                    view.border_1().border_color(rgb(0x40434a)).bg(rgb(CHROME))
                })
                .child(label)
        };
        div()
            .h(px(42.))
            .flex_shrink_0()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                tab("Commit", !self.stash_tab && !self.shelf_tab)
                    .id("commit-tab")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stash_tab = false;
                        this.shelf_tab = false;
                        this.saved_menu = None;
                        this.diff_open = false;
                        this.working_diff = None;
                        cx.notify();
                    })),
            )
            .child(
                tab("Shelf", self.shelf_tab)
                    .id("shelf-tab")
                    .on_click(cx.listener(|this, _, _, cx| this.open_shelves(cx))),
            )
            .when(
                self.snapshot.has_stashes
                    || !self.snapshot.saved_updates.is_empty()
                    || self.stash_tab,
                |view| {
                    view.child(
                        tab("Stashes", self.stash_tab)
                            .id("stashes-tab")
                            .on_click(cx.listener(|this, _, _, cx| this.open_stashes(cx))),
                    )
                },
            )
    }

    pub(super) fn open_stashes(&mut self, cx: &mut Context<Self>) {
        if self.repo.is_none() || self.busy {
            return;
        }
        self.popup = None;
        if self.shelf_tab {
            self.stash_selected = None;
            self.stash_selected_key = None;
            self.stashes.clear();
            self.stash_files.clear();
        }
        self.shelf_tab = false;
        self.saved_menu = None;
        self.stash_tab = true;
        self.diff_open = false;
        self.working_diff = None;
        self.request(Request::Stashes, cx);
        cx.notify();
    }

    pub(super) fn open_saved_changes(&mut self, cx: &mut Context<Self>) {
        self.stash_selected = self
            .snapshot
            .saved_updates
            .last()
            .map(|entry| entry.id.clone());
        self.stash_selected_key = None;
        self.stash_files.clear();
        self.stash_rows.clear();
        self.stash_pending_file = None;
        self.open_stashes(cx);
    }

    pub(super) fn receive_stashes(&mut self, mut stashes: Vec<Stash>, cx: &mut Context<Self>) {
        self.status.clear();
        let previous = self.stash_selected.clone();
        let previous_file = match self.stash_rows.get(self.stash_cursor) {
            Some(Row::File(index)) => Some(*index),
            _ => None,
        };
        for saved in self
            .snapshot
            .saved_updates
            .iter()
            .filter(|_| !self.shelf_tab)
        {
            if !stashes.iter().any(|entry| entry.id == saved.id) {
                stashes.push(Stash {
                    id: saved.id.clone(),
                    selector: String::new(),
                    message: format!("Saved changes before Update on {}", saved.branch),
                    timestamp: 0,
                });
            }
        }
        let selected = stashes
            .iter()
            .position(|entry| {
                self.stash_selected.as_ref() == Some(&entry.id)
                    && self
                        .stash_selected_key
                        .as_ref()
                        .is_none_or(|key| key == &entry.selector)
            })
            .or_else(|| {
                self.shelf_tab
                    .then(|| {
                        stashes.iter().position(|entry| {
                            self.stash_selected_key.as_ref() == Some(&entry.selector)
                        })
                    })
                    .flatten()
            })
            .or_else(|| {
                stashes
                    .iter()
                    .position(|entry| self.stash_selected.as_ref() == Some(&entry.id))
            })
            .or_else(|| {
                self.snapshot.saved_updates.iter().rev().find_map(|saved| {
                    (!self.shelf_tab)
                        .then(|| stashes.iter().position(|entry| entry.id == saved.id))
                        .flatten()
                })
            })
            .or_else(|| (!stashes.is_empty()).then_some(0));
        self.stash_selected = selected.map(|index| stashes[index].id.clone());
        self.stash_selected_key = selected.map(|index| stashes[index].selector.clone());
        self.stashes = stashes;
        self.stash_pending_file = if self.stash_selected == previous {
            previous_file.or(self.stash_pending_file)
        } else {
            None
        };
        if (self.stash_tab || self.shelf_tab) && self.stash_selected != previous {
            self.diff_open = false;
            self.working_diff = None;
            self.stash_preview_pending = false;
            self.diff.update(cx, |view, cx| view.clear(cx));
        }
        self.stash_files.clear();
        self.rebuild_stash_rows();
        if let Some(id) = self.stash_selected.clone() {
            self.request(Request::StashFiles(id), cx);
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "STASH list={} pending={}",
                self.stashes.len(),
                self.snapshot.saved_updates.len()
            );
        }
    }

    pub(super) fn rebuild_stash_rows(&mut self) {
        self.stash_rows.clear();
        for (index, stash) in self.stashes.iter().enumerate() {
            self.stash_rows.push(Row::Stash(index));
            if self.stash_selected.as_ref() == Some(&stash.id)
                && self.stash_selected_key.as_ref() == Some(&stash.selector)
            {
                self.stash_rows
                    .extend((0..self.stash_files.len()).map(Row::File));
            }
        }
        let header = self
            .stash_rows
            .iter()
            .position(|row| match row {
                Row::Stash(index) => {
                    self.stash_selected.as_ref() == Some(&self.stashes[*index].id)
                        && self.stash_selected_key.as_ref() == Some(&self.stashes[*index].selector)
                }
                _ => false,
            })
            .unwrap_or(0);
        self.stash_cursor = if !self.stash_files.is_empty()
            && let Some(file) = self.stash_pending_file.take()
        {
            header + 1 + file.min(self.stash_files.len() - 1)
        } else {
            header
        };
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "STASH_FOCUS cursor={} key={:?}",
                self.stash_cursor,
                self.stash_selected_key
            );
        }
    }

    fn choose_stash_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.stash_cursor = row;
        window.focus(&self.stash_focus);
        match self.stash_rows.get(row) {
            Some(Row::Stash(index)) => {
                let id = self.stashes[*index].id.clone();
                let key = self.stashes[*index].selector.clone();
                if self.stash_selected.as_ref() != Some(&id)
                    || self.stash_selected_key.as_ref() != Some(&key)
                {
                    self.stash_selected = Some(id.clone());
                    self.stash_selected_key = Some(key);
                    self.stash_pending_file = None;
                    self.stash_files.clear();
                    self.diff_open = false;
                    self.rebuild_stash_rows();
                    self.request(Request::StashFiles(id), cx);
                }
            }
            Some(Row::File(index)) => {
                let index = *index;
                self.open_stash_diff(index, cx);
            }
            None => {}
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "STASH_KEY key={:?} id={:?}",
                self.stash_selected_key,
                self.stash_selected
            );
        }
        cx.notify();
    }

    fn open_stash_diff(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((id, path)) = self
            .stash_selected
            .clone()
            .zip(self.stash_files.get(index).cloned())
        else {
            return;
        };
        self.diff_title = path.to_string_lossy().into_owned().into();
        self.request(Request::StashDiff(id, path), cx);
    }

    pub(super) fn preview_stash(&mut self, cx: &mut Context<Self>) {
        let index = match self.stash_rows.get(self.stash_cursor) {
            Some(Row::File(index)) => *index,
            _ => 0,
        };
        if self.stash_files.is_empty() {
            self.stash_preview_pending = true;
        } else {
            self.open_stash_diff(index, cx);
        }
    }

    fn restore_selected_stash(&mut self, pop: bool, finish: bool, cx: &mut Context<Self>) {
        if self.shelf_tab {
            if let Some(shelf) = self.selected_shelf().filter(|shelf| !shelf.state.deleted()) {
                self.request(
                    Request::ApplyShelf(shelf, pop, self.snapshot.branch.clone()),
                    cx,
                );
            }
            return;
        }
        if let Some(id) = self.stash_selected.clone() {
            self.request(
                Request::RestoreStash {
                    id,
                    entry: self
                        .selected_stash()
                        .filter(|entry| !entry.selector.is_empty()),
                    pop,
                    reinstate_index: false,
                    finish,
                    branch: None,
                    expected_branch: self.snapshot.branch.clone(),
                },
                cx,
            );
        }
    }

    pub(crate) fn unstash_closed(&mut self, request: Option<Request>, cx: &mut Context<Self>) {
        self.unstash_window = None;
        if let Some(request) = request {
            self.request(request, cx);
        }
        cx.notify();
    }

    fn open_unstash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.unstash_window.is_some() {
            return;
        }
        let Some(entry) = self.selected_stash() else {
            return;
        };
        let owner = cx.weak_entity();
        let parent = crate::modal::native_handle(window);
        let title: SharedString =
            format!("Unstash Changes in {}", self.repo.as_ref().unwrap().name()).into();
        let current = self.snapshot.branch.clone();
        let bounds = Bounds::new(
            window.bounds().center() - point(px(260.), px(145.)),
            size(px(520.), px(290.)),
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.clone()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_minimizable: false,
                is_resizable: false,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| UnstashDialog::new(owner, entry, title, current, parent, window, cx))
            },
        ) {
            Ok(dialog) => self.unstash_window = Some(dialog),
            Err(error) => self.report_push_error(format!("Cannot open Unstash: {error}"), cx),
        }
    }

    pub(super) fn stash_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = !self.busy
            && self.stash_selected.is_some()
            && (!self.shelf_tab
                || self
                    .selected_shelf()
                    .is_some_and(|shelf| !shelf.state.deleted()));
        let interrupted = self.snapshot.saved_updates.iter().any(|saved| {
            self.stash_selected.as_ref() == Some(&saved.id)
                && matches!(saved.phase, Phase::Failed | Phase::Restoring)
        });
        panel()
            .relative()
            .w(px(self.left_width))
            .flex_1()
            .flex_shrink_0()
            .child(self.stash_tabs(cx))
            .child(
                div()
                    .flex()
                    .gap(px(5.))
                    .p(px(7.))
                    .child(
                        tool("refresh", "Refresh Stashes")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_saved(cx))),
                    )
                    .child(
                        button("Apply")
                            .when(!active || interrupted, |view| view.opacity(0.45))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if active && !interrupted {
                                    this.restore_selected_stash(false, false, cx);
                                }
                            })),
                    )
                    .child(
                        button("Pop")
                            .when(!active || interrupted, |view| view.opacity(0.45))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if active && !interrupted {
                                    this.restore_selected_stash(true, false, cx);
                                }
                            })),
                    )
                    .when(!self.shelf_tab, |view| {
                        view.child(
                            button("Unstash…")
                                .when(!active || interrupted, |view| view.opacity(0.45))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if active && !interrupted {
                                        this.open_unstash(window, cx);
                                    }
                                })),
                        )
                    })
                    .when(!self.shelf_tab, |view| {
                        view.child(tool("more", "Stash Actions").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.open_saved_menu(point(px(65.), px(85.)), window, cx)
                            },
                        )))
                    })
                    .when(self.shelf_tab, |view| {
                        view.child(
                            tool("diff", "Show Diff")
                                .on_click(cx.listener(|this, _, _, cx| this.preview_stash(cx))),
                        )
                    }),
            )
            .when(self.shelf_tab, |view| {
                view.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .px(px(10.))
                        .pb(px(6.))
                        .child(
                            div()
                                .id("already-unshelved")
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(checkbox(self.shelf_show_applied))
                                .child("Already Unshelved")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shelf_show_applied = !this.shelf_show_applied;
                                    this.refresh_saved(cx);
                                })),
                        )
                        .child(
                            div()
                                .id("recently-deleted")
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(checkbox(self.shelf_show_deleted))
                                .child("Recently Deleted")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shelf_show_deleted = !this.shelf_show_deleted;
                                    this.refresh_saved(cx);
                                })),
                        ),
                )
            })
            .when(interrupted, |view| {
                view.child(
                    div()
                        .p(px(8.))
                        .child("Review the files after resolving conflicts.")
                        .child(button("Mark as restored").on_click(cx.listener(
                            |this, _, _, cx| this.restore_selected_stash(false, true, cx),
                        ))),
                )
            })
            .when(self.stash_rows.is_empty(), |view| {
                view.child(
                    div()
                        .p(px(14.))
                        .text_color(rgb(MUTED))
                        .child(if self.stash_loading {
                            "Loading stashes…"
                        } else {
                            if self.shelf_tab {
                                "No shelves"
                            } else {
                                "No stashes"
                            }
                        }),
                )
            })
            .child(crate::scrollbar::list_view(
                uniform_list(
                    "stash-tree",
                    self.stash_rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|row| {
                                let (label, file) = match &this.stash_rows[row] {
                                    Row::Stash(index) => {
                                        let stash = &this.stashes[*index];
                                        (
                                            if this.shelf_tab {
                                                stash.message.clone()
                                            } else {
                                                format!("{} {}", stash.selector, stash.message)
                                            },
                                            None,
                                        )
                                    }
                                    Row::File(index) => (
                                        this.stash_files[*index].to_string_lossy().into_owned(),
                                        Some(&this.stash_files[*index]),
                                    ),
                                };
                                div()
                                    .id(("stash-row", row))
                                    .w_full()
                                    .h(px(26.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .px(px(if file.is_some() { 28. } else { 10. }))
                                    .rounded(px(3.))
                                    .when(row == this.stash_cursor, |view| view.bg(rgb(SELECTED)))
                                    .child(file.map_or_else(
                                        || icon("branch").size(px(14.)),
                                        |path| file_icon_image(file_icon_name(path), px(14.)),
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(label),
                                    )
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            this.choose_stash_row(row, window, cx);
                                            if event.click_count() == 2 {
                                                this.preview_stash(cx);
                                            }
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(
                                            move |this, event: &MouseDownEvent, window, cx| {
                                                if matches!(
                                                    this.stash_rows.get(row),
                                                    Some(Row::Stash(_))
                                                ) {
                                                    this.choose_stash_row(row, window, cx);
                                                }
                                                this.open_saved_menu(
                                                    event.position - point(px(42.), px(44.)),
                                                    window,
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            },
                                        ),
                                    )
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .w_full()
                .min_h_0()
                .track_focus(&self.stash_focus)
                .key_context("StashesTree")
                .on_action(cx.listener(|this, _: &Next, window, cx| {
                    let next = (this.stash_cursor + 1).min(this.stash_rows.len().saturating_sub(1));
                    this.choose_stash_row(next, window, cx);
                    this.stash_scroll
                        .scroll_to_item(next, ScrollStrategy::Center);
                }))
                .on_action(cx.listener(|this, _: &Previous, window, cx| {
                    let next = this.stash_cursor.saturating_sub(1);
                    this.choose_stash_row(next, window, cx);
                    this.stash_scroll
                        .scroll_to_item(next, ScrollStrategy::Center);
                }))
                .on_action(cx.listener(|this, _: &Preview, _, cx| this.preview_stash(cx))),
                &self.stash_scroll,
            ))
            .on_action(cx.listener(|this, _: &Remove, window, cx| {
                this.saved_operation(Operation::Delete, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ContextMenu, window, cx| {
                this.open_saved_menu(point(px(30.), px(110.)), window, cx)
            }))
            .when_some(self.saved_menu, |view, position| {
                view.child(self.saved_context(position, cx))
            })
            .into_any_element()
    }
}
