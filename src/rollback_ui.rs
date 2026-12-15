use super::*;
use crate::modal::{Ownership, native_handle};
use rustgit_client::rollback::{Preferences, Prepared};

actions!(
    rollback_dialog,
    [
        Accept, Cancel, Next, Previous, Toggle, Down, Up, First, Last, SelectAll, Collapse, Expand
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("RollbackDialog")),
        KeyBinding::new("escape", Cancel, Some("RollbackDialog")),
        KeyBinding::new("tab", Next, Some("RollbackDialog")),
        KeyBinding::new("shift-tab", Previous, Some("RollbackDialog")),
        KeyBinding::new("space", Toggle, Some("RollbackDialog")),
        KeyBinding::new("down", Down, Some("RollbackTree")),
        KeyBinding::new("up", Up, Some("RollbackTree")),
        KeyBinding::new("home", First, Some("RollbackTree")),
        KeyBinding::new("end", Last, Some("RollbackTree")),
        KeyBinding::new("ctrl-a", SelectAll, Some("RollbackTree")),
        KeyBinding::new("left", Collapse, Some("RollbackTree")),
        KeyBinding::new("right", Expand, Some("RollbackTree")),
    ]);
}

impl Client {
    pub(super) fn start_rollback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_rollback() || self.rollback_window.is_some() {
            return;
        }
        let selected = self
            .selected_changes()
            .into_iter()
            .filter(|change| !change.untracked())
            .collect();
        self.changes_menu = None;
        let owner = window
            .window_handle()
            .downcast::<Client>()
            .expect("the main client window");
        let parent = native_handle(window);
        let root = self.repo.as_ref().unwrap().root.clone();
        let bounds = Bounds::new(
            window.bounds().center() - point(px(190.), px(281.5)),
            size(px(380.), px(563.)),
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Rollback Changes".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(320.), px(350.))),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| RollbackDialog::new(owner, root, parent, window, cx)),
        ) {
            Ok(dialog) => {
                self.rollback_window = Some(dialog);
                let epoch = self.epoch;
                self.request(Request::PrepareRollback(selected), cx);
                if epoch == self.epoch {
                    let _ = dialog.update(cx, |dialog, _, cx| {
                        dialog.fail(
                            "The Git worker is busy. Close this dialog and try again.".into(),
                            cx,
                        )
                    });
                }
            }
            Err(error) => {
                self.report_push_error(format!("Cannot open Rollback Changes: {error}"), cx)
            }
        }
    }
    pub(super) fn accept_rollback(&mut self, event: Event, cx: &mut Context<Self>) {
        let Some(dialog) = self.rollback_window else {
            return;
        };
        match event.result {
            Ok(Response::RollbackPrepared(prepared)) => {
                let _ = dialog.update(cx, |dialog, window, cx| {
                    dialog.prepared(prepared, window, cx)
                });
            }
            Ok(Response::RollbackFinished) => {
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!("ROLLBACK finished");
                }
                self.status.clear();
                let _ = dialog.update(cx, |_, window, _| window.remove_window());
                self.request(Request::Status, cx);
            }
            Ok(Response::Cancelled) => {
                let _ = dialog.update(cx, |dialog, _, cx| {
                    dialog.fail("Rollback was cancelled.".into(), cx)
                });
            }
            Err(error) => {
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!("ROLLBACK failed error={error}");
                }
                let _ = dialog.update(cx, |dialog, _, cx| dialog.fail(error.to_string(), cx));
                self.request(Request::Status, cx);
            }
            _ => {}
        }
        self.flush_watch(cx);
        cx.notify();
    }
}

pub(super) struct RollbackDialog {
    ownership: Option<Ownership>,
    owner: WindowHandle<Client>,
    root: PathBuf,
    focus: FocusHandle,
    controls: [FocusHandle; 4],
    prepared: Option<Box<Prepared>>,
    included: HashSet<usize>,
    preferences: Preferences,
    preferences_loaded: bool,
    selection: ChangeSelection,
    collapsed: HashSet<PathBuf>,
    rows: Vec<FileRow>,
    scroll: UniformListScrollHandle,
    loading: bool,
    applying: bool,
    error: Option<String>,
    diagnostics: bool,
}

impl RollbackDialog {
    fn new(
        owner: WindowHandle<Client>,
        root: PathBuf,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls = std::array::from_fn(|_| cx.focus_handle());
        window.focus(&controls[0]);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.upgrade().is_none_or(|dialog| {
                dialog.update(cx, |dialog, cx| {
                    if dialog.applying {
                        return false;
                    }
                    dialog.save_preferences(window, cx);
                    true
                })
            })
        });
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, window, cx| {
                    client.rollback_window = None;
                    window.activate_window();
                    window.focus(&client.changes_focus);
                    if client.watch_diagnostics {
                        rustgit_client::diagnostic!("ROLLBACK closed");
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            root,
            focus: cx.focus_handle(),
            controls,
            prepared: None,
            included: HashSet::new(),
            preferences: Preferences::default(),
            preferences_loaded: false,
            selection: ChangeSelection::default(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            loading: true,
            applying: false,
            error: None,
            diagnostics: std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some(),
        }
    }
    fn prepared(&mut self, prepared: Box<Prepared>, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences = prepared.preferences;
        self.preferences_loaded = true;
        self.included = prepared.included.iter().copied().collect();
        self.prepared = Some(prepared);
        self.loading = false;
        self.applying = false;
        self.rebuild();
        if let Some(size) = self.preferences.size {
            window.resize(gpui::size(px(size[0]), px(size[1])));
        }
        let cursor = self.prepared.as_ref().and_then(|prepared| {
            prepared
                .included
                .first()
                .map(|index| prepared.entries[*index].change.path.clone())
        });
        if let Some(path) = cursor
            && let Some(row) = self.rows.iter().position(|row| row.path == path)
        {
            self.choose(row, false, false, window, cx);
        }
        window.focus(&self.controls[0]);
        self.diagnostic();
        cx.notify();
    }
    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.loading = false;
        self.applying = false;
        self.prepared = None;
        self.error = Some(error);
        cx.notify();
    }
    fn rebuild(&mut self) {
        let Some(prepared) = &self.prepared else {
            return;
        };
        self.rows.clear();
        self.rows.push(FileRow {
            path: PathBuf::new(),
            label: "Changes".into(),
            depth: 0,
            folder: true,
            file_count: prepared.entries.len(),
        });
        if !self.collapsed.contains(&PathBuf::new()) {
            let paths = prepared
                .entries
                .iter()
                .map(|entry| entry.change.path.clone())
                .collect::<Vec<_>>();
            self.rows.extend(
                file_tree(&paths, &self.collapsed)
                    .into_iter()
                    .map(|mut row| {
                        row.depth += 1;
                        row
                    }),
            );
        }
    }
    fn indices(&self, row: usize) -> Vec<usize> {
        let Some(node) = self.rows.get(row) else {
            return Vec::new();
        };
        self.prepared.as_ref().map_or_else(Vec::new, |prepared| {
            prepared
                .entries
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    (if node.folder {
                        entry.change.path.starts_with(&node.path)
                    } else {
                        entry.change.path == node.path
                    })
                    .then_some(index)
                })
                .collect()
        })
    }
    fn choose(
        &mut self,
        row: usize,
        extend: bool,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = &self.rows;
        self.selection.choose_by(
            rows.len(),
            row,
            extend,
            toggle,
            |key| {
                rows.iter()
                    .position(|row| *key == ChangeKey::File(row.path.clone()))
            },
            |index| ChangeKey::File(rows[index].path.clone()),
        );
        window.focus(&self.controls[0]);
        cx.notify();
    }
    fn cursor(&self) -> usize {
        self.selection
            .cursor
            .as_ref()
            .and_then(|key| {
                self.rows
                    .iter()
                    .position(|row| *key == ChangeKey::File(row.path.clone()))
            })
            .unwrap_or(0)
    }
    fn toggle_rows(&mut self, rows: Vec<usize>, cx: &mut Context<Self>) {
        if self.loading || self.prepared.is_none() {
            return;
        }
        let indices: HashSet<_> = rows.into_iter().flat_map(|row| self.indices(row)).collect();
        let remove = indices.iter().all(|index| self.included.contains(index));
        for index in indices {
            if remove {
                self.included.remove(&index);
            } else {
                self.included.insert(index);
            }
        }
        self.diagnostic();
        cx.notify();
    }
    fn added_enabled(&self) -> bool {
        self.prepared.as_ref().is_some_and(|prepared| {
            self.included
                .iter()
                .any(|index| prepared.entries[*index].added)
        })
    }
    fn accept_enabled(&self) -> bool {
        !self.loading && self.prepared.is_some() && !self.included.is_empty()
    }
    fn diagnostic(&self) {
        if self.diagnostics {
            rustgit_client::diagnostic!(
                "ROLLBACK ready={} included={} delete_added={} added_enabled={}",
                !self.loading && self.prepared.is_some(),
                self.included.len(),
                self.preferences.delete_added,
                self.added_enabled()
            );
        }
    }
    fn save_preferences(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.preferences_loaded {
            return;
        }
        self.preferences.size = Some([
            f32::from(window.bounds().size.width),
            f32::from(window.bounds().size.height),
        ]);
        let preferences = self.preferences;
        let root = self.root.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = preferences.save(&root) {
                    log::warn!("Cannot save the Rollback preferences: {error}");
                }
            })
            .detach();
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.applying {
            self.save_preferences(window, cx);
            window.remove_window();
        }
    }
    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls[3].is_focused(window) {
            self.close(window, cx);
            return;
        }
        if !self.accept_enabled() {
            return;
        }
        self.save_preferences(window, cx);
        let prepared = self.prepared.take().unwrap();
        let included = self.included.iter().copied().collect();
        self.loading = true;
        self.applying = true;
        let delete_added = self.preferences.delete_added;
        let result = self.owner.update(cx, |client, _, cx| {
            let epoch = client.epoch;
            client.request(Request::ApplyRollback(prepared, included, delete_added), cx);
            epoch != client.epoch
        });
        if !matches!(result, Ok(true)) {
            self.fail(
                "The Git worker is busy. Close this dialog and try again.".into(),
                cx,
            );
        }
        cx.notify();
    }
    fn tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .controls
            .iter()
            .position(|handle| handle.is_focused(window))
            .unwrap_or(0);
        for step in 1..=4 {
            let index = (current as isize + delta * step).rem_euclid(4) as usize;
            if !self.loading
                && (index == 0
                    || index == 1 && self.added_enabled()
                    || index == 2 && self.accept_enabled()
                    || index == 3)
            {
                window.focus(&self.controls[index]);
                break;
            }
        }
        cx.notify();
    }
    fn move_row(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let row = self
            .cursor()
            .saturating_add_signed(delta)
            .min(self.rows.len() - 1);
        self.choose(row, false, false, window, cx);
        self.scroll.scroll_to_item(row, ScrollStrategy::Center);
    }
    fn expand_row(&mut self, expanded: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor();
        if let Some(row) = self.rows.get(cursor)
            && row.folder
        {
            if expanded {
                self.collapsed.remove(&row.path);
            } else {
                self.collapsed.insert(row.path.clone());
            }
            self.rebuild();
            cx.notify();
        }
    }
    fn row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows[index];
        let files = self.indices(index);
        let checked = files
            .iter()
            .filter(|index| self.included.contains(index))
            .count();
        let included = if checked == files.len() && checked > 0 {
            2
        } else if checked > 0 {
            1
        } else {
            0
        };
        let selected = self
            .selection
            .selected
            .contains(&ChangeKey::File(row.path.clone()));
        let color = if row.folder {
            TEXT
        } else if self.prepared.as_ref().is_some_and(|prepared| {
            files
                .first()
                .is_some_and(|index| prepared.entries[*index].added)
        }) {
            0x6aab73
        } else {
            BLUE
        };
        div()
            .id(("rollback-row", index))
            .h(px(24.))
            .w_full()
            .pl(px(4. + row.depth as f32 * 18.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(4.))
            .when(selected, |view| view.bg(rgb(SELECTED)))
            .child(
                div()
                    .id(("rollback-expand", index))
                    .w(px(16.))
                    .when(row.folder, |view| {
                        view.child(icon(if self.collapsed.contains(&row.path) {
                            "right"
                        } else {
                            "down"
                        }))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.rows[index].folder {
                            let path = this.rows[index].path.clone();
                            if !this.collapsed.remove(&path) {
                                this.collapsed.insert(path);
                            }
                            this.rebuild();
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .id(("rollback-check", index))
                    .child(inclusion_checkbox(included))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.choose(index, false, false, window, cx);
                        this.toggle_rows(vec![index], cx);
                    })),
            )
            .when(index > 0, |view| {
                view.child(if row.folder {
                    icon("folder").into_any_element()
                } else {
                    file_icon(&row.path).into_any_element()
                })
            })
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(rgb(color))
                    .child(row.label.clone()),
            )
            .when(row.folder, |view| {
                view.child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb(MUTED))
                        .child(file_count(row.file_count)),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let modifiers = event.modifiers();
                this.choose(index, modifiers.shift, modifiers.control, window, cx);
                if event.click_count() == 2 {
                    let expanded = !this.collapsed.contains(&this.rows[index].path);
                    this.expand_row(!expanded, cx);
                }
            }))
            .into_any_element()
    }
}

impl Render for RollbackDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut counts = [0usize; 3];
        if let Some(prepared) = &self.prepared {
            for index in &self.included {
                let entry = &prepared.entries[*index];
                counts[if entry.added {
                    1
                } else if entry.change.index == b'D' || entry.change.worktree == b'D' {
                    2
                } else {
                    0
                }] += 1;
            }
        }
        let legend = [
            (counts[0], "modified"),
            (counts[1], "added"),
            (counts[2], "deleted"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, label)| format!("{count} {label}"))
        .collect::<Vec<_>>()
        .join(", ");
        div()
            .size_full()
            .relative()
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .flex()
            .flex_col()
            .p(px(16.))
            .pt(px(50.))
            .pb(px(10.))
            .gap(px(8.))
            .child(
                div()
                    .id("rollback-titlebar")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(40.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon("app-logo"))
                    .child("Rollback Changes")
                    .child(div().flex_1())
                    .child(
                        tool_enabled(
                            "close",
                            if self.applying {
                                "Rollback is in progress"
                            } else {
                                "Close"
                            },
                            !self.applying,
                        )
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .key_context("RollbackDialog")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Accept, window, cx| this.accept(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close(window, cx)))
            .capture_action(cx.listener(|this, _: &Next, window, cx| {
                this.tab(1, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Previous, window, cx| {
                this.tab(-1, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Toggle, window, cx| {
                if this.controls[0].is_focused(window) {
                    let rows = this
                        .rows
                        .iter()
                        .enumerate()
                        .filter_map(|(index, row)| {
                            this.selection
                                .selected
                                .contains(&ChangeKey::File(row.path.clone()))
                                .then_some(index)
                        })
                        .collect();
                    this.toggle_rows(rows, cx);
                } else if this.controls[1].is_focused(window) && this.added_enabled() {
                    this.preferences.delete_added = !this.preferences.delete_added;
                    this.diagnostic();
                    cx.notify();
                } else if this.controls[2].is_focused(window) {
                    this.accept(window, cx);
                } else if this.controls[3].is_focused(window) {
                    this.close(window, cx);
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .h(px(24.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(div().flex_1())
                    .child(
                        tool("up", "Expand All").on_click(cx.listener(|this, _, _, cx| {
                            this.collapsed.clear();
                            this.rebuild();
                            cx.notify();
                        })),
                    )
                    .child(
                        tool("down", "Collapse All").on_click(cx.listener(|this, _, _, cx| {
                            this.collapsed.insert(PathBuf::new());
                            this.rebuild();
                            cx.notify();
                        })),
                    ),
            )
            .child(crate::scrollbar::list_view(
                uniform_list(
                    "rollback-tree",
                    self.rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|index| this.row(index, cx)).collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .w_full()
                .p(px(4.))
                .border_1()
                .border_color(rgb(BORDER))
                .track_focus(&self.controls[0])
                .key_context("RollbackTree")
                .on_action(cx.listener(|this, _: &Down, window, cx| this.move_row(1, window, cx)))
                .on_action(cx.listener(|this, _: &Up, window, cx| this.move_row(-1, window, cx)))
                .on_action(cx.listener(|this, _: &First, window, cx| {
                    this.choose(0, false, false, window, cx);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }))
                .on_action(cx.listener(|this, _: &Last, window, cx| {
                    if !this.rows.is_empty() {
                        let row = this.rows.len() - 1;
                        this.choose(row, false, false, window, cx);
                        this.scroll.scroll_to_item(row, ScrollStrategy::Bottom);
                    }
                }))
                .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                    if !this.rows.is_empty() {
                        this.choose(0, false, false, window, cx);
                        this.choose(this.rows.len() - 1, true, false, window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &Collapse, _, cx| this.expand_row(false, cx)))
                .on_action(cx.listener(|this, _: &Expand, _, cx| this.expand_row(true, cx))),
                &self.scroll,
            ))
            .child(
                div()
                    .min_h(px(20.))
                    .text_color(rgb(if self.error.is_some() { 0xf57e84 } else { BLUE }))
                    .whitespace_normal()
                    .child(self.error.clone().unwrap_or_else(|| {
                        if self.loading {
                            "Loading Changes…".into()
                        } else {
                            legend
                        }
                    })),
            )
            .child(
                div()
                    .id("rollback-delete-added")
                    .track_focus(&self.controls[1])
                    .h(px(24.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(3.))
                    .when(self.controls[1].is_focused(window), |view| {
                        view.border_1().border_color(rgb(BLUE))
                    })
                    .when(!self.added_enabled(), |view| view.opacity(0.4))
                    .child(checkbox(self.preferences.delete_added))
                    .child("Delete local copies of added files")
                    .on_click(cx.listener(|this, event, window, cx| {
                        if matches!(event, ClickEvent::Mouse(_)) && this.added_enabled() {
                            this.preferences.delete_added = !this.preferences.delete_added;
                            window.focus(&this.controls[1]);
                            this.diagnostic();
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .id("rollback-footer")
                    .h(px(30.))
                    .mt(px(6.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .gap(px(12.))
                    .child(
                        button("Rollback")
                            .track_focus(&self.controls[2])
                            .bg(rgb(0x3574f0))
                            .border_color(rgb(if self.controls[2].is_focused(window) {
                                BLUE
                            } else {
                                0x3574f0
                            }))
                            .when(!self.accept_enabled(), |view| view.opacity(0.45))
                            .on_click(cx.listener(|this, event, window, cx| {
                                if matches!(event, ClickEvent::Mouse(_)) {
                                    window.focus(&this.controls[2]);
                                    this.accept(window, cx);
                                }
                            })),
                    )
                    .child(
                        button("Close")
                            .track_focus(&self.controls[3])
                            .border_color(rgb(if self.controls[3].is_focused(window) {
                                BLUE
                            } else {
                                0x43454a
                            }))
                            .when(self.applying, |view| {
                                view.opacity(0.45).tooltip(|_, cx| {
                                    cx.new(|_| Hint("Rollback is in progress".into())).into()
                                })
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
    }
}
