use super::*;
use rustgit_client::git::Change;

actions!(
    changes_context,
    [
        ContextMenu,
        Rollback,
        Jump,
        Add,
        DeleteFiles,
        Next,
        Previous,
        First,
        Last,
        Accept,
        Cancel
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("shift-f10", ContextMenu, Some("ChangesTree")),
        KeyBinding::new("menu", ContextMenu, Some("ChangesTree")),
        KeyBinding::new("ctrl-alt-z", Rollback, Some("ChangesTree")),
        KeyBinding::new("f4", Jump, Some("ChangesTree")),
        KeyBinding::new("ctrl-alt-a", Add, Some("ChangesTree")),
        KeyBinding::new("delete", DeleteFiles, Some("ChangesTree")),
        KeyBinding::new("down", Next, Some("ChangesMenu")),
        KeyBinding::new("up", Previous, Some("ChangesMenu")),
        KeyBinding::new("home", First, Some("ChangesMenu")),
        KeyBinding::new("end", Last, Some("ChangesMenu")),
        KeyBinding::new("enter", Accept, Some("ChangesMenu")),
        KeyBinding::new("space", Accept, Some("ChangesMenu")),
        KeyBinding::new("escape", Cancel, Some("ChangesMenu")),
    ]);
}

pub(super) struct Menu {
    position: Point<Pixels>,
    cursor: usize,
    pointer: Option<Point<Pixels>>,
}
#[derive(Clone, Copy)]
enum Operation {
    Commit,
    Rollback,
    Diff,
    Source,
    Copy,
    Add,
    Delete,
    Shelve,
    Refresh,
}
struct Item {
    label: &'static str,
    shortcut: &'static str,
    icon: &'static str,
    operation: Operation,
    enabled: bool,
    separator: bool,
}

impl Client {
    pub(super) fn selected_changes(&self) -> Vec<Change> {
        self.change_selection
            .changes(&self.snapshot.changes)
            .cloned()
            .collect()
    }
    pub(super) fn can_rollback(&self) -> bool {
        !self.busy
            && !self.saving_working_edit()
            && self.repo.is_some()
            && self
                .change_selection
                .changes(&self.snapshot.changes)
                .any(|change| !change.untracked())
    }
    fn changes_operations(&self) -> Vec<Item> {
        let (selected, tracked, copyable) =
            self.change_selection.changes(&self.snapshot.changes).fold(
                (0usize, false, false),
                |(count, tracked, copyable), change| {
                    (
                        count + 1,
                        tracked || !change.untracked(),
                        copyable
                            || change.conflicted()
                            || change.index != b'D' && change.worktree != b'D',
                    )
                },
            );
        let active = !self.busy && self.repo.is_some();
        let files = active && selected > 0;
        let deletable = active
            && self
                .change_selection
                .changes(&self.snapshot.changes)
                .any(Change::can_delete_working_file);
        let mut items = vec![
            Item {
                label: if selected == 1 {
                    "Commit File…"
                } else {
                    "Commit Files…"
                },
                shortcut: "",
                icon: "commit",
                operation: Operation::Commit,
                enabled: files,
                separator: false,
            },
            Item {
                label: "Rollback…",
                shortcut: "Ctrl+Alt+Z",
                icon: "revert",
                operation: Operation::Rollback,
                enabled: active && tracked,
                separator: false,
            },
            Item {
                label: "Show Diff",
                shortcut: "Ctrl+D",
                icon: "diff",
                operation: Operation::Diff,
                enabled: files,
                separator: false,
            },
            Item {
                label: "Jump to Source",
                shortcut: "F4",
                icon: "",
                operation: Operation::Source,
                enabled: files,
                separator: false,
            },
            Item {
                label: "Copy Path/Reference…",
                shortcut: "",
                icon: "",
                operation: Operation::Copy,
                enabled: files,
                separator: false,
            },
            Item {
                label: "Add to VCS",
                shortcut: "Ctrl+Alt+A",
                icon: "add",
                operation: Operation::Add,
                enabled: files,
                separator: true,
            },
            Item {
                label: "Shelve Changes…",
                shortcut: "",
                icon: "shelve",
                operation: Operation::Shelve,
                enabled: files && tracked,
                separator: true,
            },
            Item {
                label: "Delete…",
                shortcut: "Delete",
                icon: "",
                operation: Operation::Delete,
                enabled: deletable,
                separator: true,
            },
            Item {
                label: "Refresh",
                shortcut: "",
                icon: "refresh",
                operation: Operation::Refresh,
                enabled: active,
                separator: true,
            },
        ];
        items.retain(|item| !matches!(item.operation, Operation::Copy) || copyable);
        items.retain(|item| !matches!(item.operation, Operation::Delete) || deletable);
        items
    }
    pub(super) fn open_changes_context(
        &mut self,
        row: Option<usize>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.repo.is_none() || self.busy {
            return;
        }
        if let Some(row) = row {
            self.change_selection.context(self.change_key(row));
            self.selected_change = self.change_rows[row];
        }
        self.popup = None;
        self.saved_menu = None;
        self.log_filters.menu = None;
        let items = self.changes_operations();
        self.changes_menu = Some(Menu {
            position: point(
                px(f32::from(position.x)
                    .clamp(0., (f32::from(window.viewport_size().width) - 320.).max(0.))),
                px(f32::from(position.y).clamp(
                    0.,
                    (f32::from(window.viewport_size().height) - 256.).max(0.),
                )),
            ),
            cursor: items.iter().position(|item| item.enabled).unwrap_or(0),
            pointer: None,
        });
        window.focus(&self.changes_menu_focus);
        self.change_diagnostics();
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "CHANGES_MENU opened selected={} checked={}",
                self.selected_changes().len(),
                self.checked.len()
            );
        }
        cx.notify();
    }
    pub(super) fn changes_context_key(
        &mut self,
        _: &ContextMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.change_cursor_row().unwrap_or(0);
        let offset = f32::from(self.changes_scroll.0.borrow().base_handle.offset().y);
        self.open_changes_context(
            None,
            point(px(80.), px((120. + row as f32 * 24. + offset).max(120.))),
            window,
            cx,
        );
    }
    pub(super) fn rollback_changes_key(
        &mut self,
        _: &Rollback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_rollback(window, cx);
    }
    pub(super) fn changes_jump_key(
        &mut self,
        _: &Jump,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_changes_operation(Operation::Source, window, cx);
    }
    pub(super) fn changes_add_key(&mut self, _: &Add, window: &mut Window, cx: &mut Context<Self>) {
        self.run_changes_operation(Operation::Add, window, cx);
    }
    fn close_changes_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.changes_menu = None;
        window.focus(&self.changes_focus);
        cx.notify();
    }
    fn move_changes_context(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.changes_operations();
        if let Some(menu) = &mut self.changes_menu {
            for step in 1..=items.len() {
                let index = (menu.cursor as isize + delta * step as isize)
                    .rem_euclid(items.len() as isize) as usize;
                if items[index].enabled {
                    menu.cursor = index;
                    break;
                }
            }
        }
        cx.notify();
    }
    fn accept_changes_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &self.changes_menu {
            let item = &self.changes_operations()[menu.cursor];
            if item.enabled {
                let operation = item.operation;
                self.close_changes_context(window, cx);
                self.run_changes_operation(operation, window, cx);
            }
        }
    }
    fn run_changes_operation(
        &mut self,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if matches!(operation, Operation::Copy) {
            self.request_copy_paths(true, window, cx);
            return;
        }
        let changes = self.selected_changes();
        if changes.is_empty() && !matches!(operation, Operation::Refresh) {
            return;
        }
        match operation {
            Operation::Commit => {
                self.checked = changes.iter().map(|change| change.path.clone()).collect();
                self.commit_action(&CommitAction, window, cx);
            }
            Operation::Rollback => self.start_rollback(window, cx),
            Operation::Diff => {
                if self.selected_change.is_none() {
                    self.selected_change = self
                        .snapshot
                        .changes
                        .iter()
                        .position(|change| changes.contains(change));
                }
                self.show_working_diff(cx);
            }
            Operation::Source => {
                if let Some(change) = changes.iter().find(|change| change.worktree != b'D') {
                    self.request(Request::ProjectFile(change.path.clone()), cx);
                }
            }
            Operation::Add => self.request(Request::AddToVcs(changes), cx),
            Operation::Delete => self.confirm_delete_working_files(changes, window, cx),
            Operation::Shelve => self.request(
                Request::Shelve {
                    changes: changes
                        .into_iter()
                        .filter(|change| !change.untracked())
                        .collect(),
                    message: self.message.read(cx).text_owned(),
                    expected_branch: self.snapshot.branch.clone(),
                },
                cx,
            ),
            Operation::Refresh => self.refresh(&Refresh, window, cx),
            Operation::Copy => unreachable!("the copy popup uses its own request"),
        }
        self.change_diagnostics();
    }

    pub(super) fn delete_changes_key(
        &mut self,
        _: &DeleteFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_changes_operation(Operation::Delete, window, cx);
    }

    fn confirm_delete_working_files(
        &mut self,
        mut changes: Vec<Change>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        changes.retain(Change::can_delete_working_file);
        let Some(repo) = self.repo.as_ref().filter(|_| !changes.is_empty()) else {
            return;
        };
        let root = repo.root.clone();
        let message = if changes.len() == 1 {
            format!("Delete {}?", changes[0].path.display())
        } else {
            format!("Delete {} selected files?", changes.len())
        };
        let confirmed = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("The files will be deleted from disk."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn(async move |owner, cx| {
            if confirmed.await != Ok(0) {
                return;
            }
            let _ = owner.update(cx, |this, cx| {
                if this.repo.as_ref().is_none_or(|repo| repo.root != root) {
                    return;
                }
                if changes.iter().any(|change| this.dirty_file(&change.path)) {
                    this.report_push_error(
                        "Save the selected files before deleting them.".into(),
                        cx,
                    );
                    return;
                }
                this.request(Request::DeleteWorkingFiles(changes), cx);
            });
        })
        .detach();
    }
    pub(super) fn changes_context_menu(&self, menu: &Menu, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("changes-context")
            .absolute()
            .left(menu.position.x)
            .top(menu.position.y)
            .w(px(320.))
            .py(px(5.))
            .px(px(5.))
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(7.))
            .shadow_lg()
            .occlude()
            .key_context("ChangesMenu")
            .track_focus(&self.changes_menu_focus)
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.close_changes_context(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_changes_context(1, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.move_changes_context(-1, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| {
                let last = this.changes_operations().len() - 1;
                if let Some(menu) = &mut this.changes_menu {
                    menu.cursor = last;
                }
                this.move_changes_context(1, cx);
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| {
                if let Some(menu) = &mut this.changes_menu {
                    menu.cursor = 0;
                }
                this.move_changes_context(-1, cx);
            }))
            .on_action(
                cx.listener(|this, _: &Cancel, window, cx| this.close_changes_context(window, cx)),
            )
            .on_action(cx.listener(Self::accept_changes_context_action))
            .children(
                self.changes_operations()
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| {
                        div()
                            .flex()
                            .flex_col()
                            .when(item.separator, |view| {
                                view.child(div().h(px(1.)).my(px(4.)).mx(px(5.)).bg(rgb(0x393b40)))
                            })
                            .child(
                                div()
                                    .id(index)
                                    .h(px(26.))
                                    .px(px(6.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .rounded(px(4.))
                                    .when(item.enabled && menu.cursor == index, |view| {
                                        view.bg(rgb(SELECTED))
                                    })
                                    .when(!item.enabled, |view| view.opacity(0.4))
                                    .child(div().w(px(16.)).when(!item.icon.is_empty(), |view| {
                                        view.child(icon(item.icon))
                                    }))
                                    .child(item.label)
                                    .child(div().flex_1())
                                    .child(div().text_color(rgb(MUTED)).child(item.shortcut))
                                    .on_mouse_move(cx.listener(
                                        move |this, event: &MouseMoveEvent, _, cx| {
                                            if let Some(menu) = &mut this.changes_menu
                                                && menu.pointer != Some(event.position)
                                            {
                                                menu.pointer = Some(event.position);
                                                if item.enabled && menu.cursor != index {
                                                    menu.cursor = index;
                                                    cx.notify();
                                                }
                                            }
                                        },
                                    ))
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            if !matches!(event, ClickEvent::Mouse(_)) {
                                                return;
                                            }
                                            if item.enabled {
                                                this.close_changes_context(window, cx);
                                                this.run_changes_operation(
                                                    item.operation,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        },
                                    )),
                            )
                    }),
            )
            .into_any_element()
    }
    fn accept_changes_context_action(
        &mut self,
        _: &Accept,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_changes_context(window, cx);
    }
}
