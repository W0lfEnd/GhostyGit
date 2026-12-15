use super::*;
use crate::modal::{Ownership, native_handle};
use rustgit_client::copy_path::{Format, Paths};

actions!(
    copy_paths,
    [Absolute, Next, Previous, First, Last, Accept, Cancel]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-c", Absolute, Some("ChangesTree")),
        KeyBinding::new("ctrl-shift-c", Absolute, Some("CopyPaths")),
        KeyBinding::new("down", Next, Some("CopyPaths")),
        KeyBinding::new("up", Previous, Some("CopyPaths")),
        KeyBinding::new("home", First, Some("CopyPaths")),
        KeyBinding::new("end", Last, Some("CopyPaths")),
        KeyBinding::new("pageup", First, Some("CopyPaths")),
        KeyBinding::new("pagedown", Last, Some("CopyPaths")),
        KeyBinding::new("enter", Accept, Some("CopyPaths")),
        KeyBinding::new("escape", Cancel, Some("CopyPaths")),
    ]);
}

enum Intent {
    Popup(Anchor),
    Absolute,
}
struct Anchor {
    position: Point<Pixels>,
    window: Option<AnyWindowHandle>,
    focus: Option<FocusHandle>,
}
#[derive(Default)]
pub(super) struct State {
    window: Option<WindowHandle<CopyPopup>>,
    requested: Option<Intent>,
    ready: Option<(Paths, Anchor)>,
}

impl Client {
    pub(super) fn request_tab_copy_paths(
        &mut self,
        path: PathBuf,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.repo.is_none() {
            return;
        }
        self.copy_paths.requested = Some(Intent::Popup(Anchor {
            position,
            window: Some(window.window_handle()),
            focus: window.focused(cx),
        }));
        let epoch = self.epoch;
        self.request(Request::CopyPaths(vec![path]), cx);
        if self.epoch == epoch {
            self.copy_paths.requested = None;
        }
    }
    pub(super) fn dismiss_copy_paths(&mut self, cx: &mut Context<Self>) {
        self.copy_paths.requested = None;
        self.copy_paths.ready = None;
        if let Some(popup) = self.copy_paths.window.take() {
            let _ = popup.update(cx, |popup, window, _| {
                popup.restore = false;
                popup.close(window);
            });
        }
    }
    pub(super) fn request_copy_paths(
        &mut self,
        popup: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.repo.is_none() {
            return;
        }
        let paths: Vec<_> = self
            .change_selection
            .ordered_changes(&self.snapshot.changes, &self.change_order)
            .map(|change| change.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        let row = self.change_cursor_row().unwrap_or(0);
        let offset = f32::from(self.changes_scroll.0.borrow().base_handle.offset().y);
        self.copy_paths.requested = Some(if popup {
            Intent::Popup(Anchor {
                position: point(
                    px(93.),
                    px((122. + (row + 1) as f32 * 24. + offset).max(122.)),
                ),
                window: None,
                focus: Some(self.changes_focus.clone()),
            })
        } else {
            Intent::Absolute
        });
        let epoch = self.epoch;
        self.request(Request::CopyPaths(paths), cx);
        if self.epoch == epoch {
            self.copy_paths.requested = None;
        }
    }
    pub(super) fn copy_absolute_paths(
        &mut self,
        _: &Absolute,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_copy_paths(false, window, cx);
    }
    pub(super) fn receive_copy_paths(&mut self, paths: Paths, cx: &mut Context<Self>) {
        let Some(intent) = self.copy_paths.requested.take() else {
            return;
        };
        if paths.is_empty() {
            self.status.clear();
            cx.notify();
            return;
        }
        self.operation_feedback = None;
        self.status.clear();
        match intent {
            Intent::Popup(position) => self.copy_paths.ready = Some((paths, position)),
            Intent::Absolute => {
                self.status = copy(&paths, Format::Absolute, self.watch_diagnostics, cx)
            }
        }
        cx.notify();
    }
    pub(super) fn present_copy_paths(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_paths.window.is_some()
            || self.copy_paths.ready.as_ref().is_some_and(|(_, anchor)| {
                anchor.window.unwrap_or_else(|| self.main_window.into()) != window.window_handle()
            })
        {
            return;
        }
        let Some((paths, anchor)) = self.copy_paths.ready.take() else {
            return;
        };
        cx.defer_in(window, move |this, window, cx| {
            let owner = this.main_window;
            let host = window.window_handle();
            let parent = native_handle(window);
            let formats: Vec<_> = Format::ALL
                .into_iter()
                .filter(|format| paths.available(*format))
                .collect();
            let height =
                47. + formats.len() as f32 * 24.
                    + if formats.iter().any(|format| {
                        matches!(format, Format::ContentRoot | Format::RepositoryRoot)
                    }) {
                        9.
                    } else {
                        0.
                    };
            let display = window
                .display(cx)
                .map_or_else(|| window.bounds(), |display| display.bounds());
            let mut origin = window.bounds().origin + anchor.position;
            origin.x = origin
                .x
                .max(display.origin.x)
                .min((display.right() - px(500.)).max(display.origin.x));
            origin.y = origin
                .y
                .max(display.origin.y)
                .min((display.bottom() - px(height)).max(display.origin.y));
            match cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        origin,
                        size(px(500.), px(height)),
                    ))),
                    titlebar: None,
                    kind: WindowKind::PopUp,
                    is_minimizable: false,
                    is_movable: false,
                    is_resizable: true,
                    window_min_size: Some(size(px(280.), px(95.))),
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| {
                        CopyPopup::new(owner, paths, parent, (host, anchor.focus), window, cx)
                    })
                },
            ) {
                Ok(popup) => this.copy_paths.window = Some(popup),
                Err(error) => this.report_push_error(format!("Cannot open Copy: {error}"), cx),
            }
        });
    }
}

fn copy(paths: &Paths, format: Format, diagnostics: bool, cx: &mut App) -> String {
    let text = paths.text(format);
    let bytes = text.len();
    let expected = diagnostics.then(|| text.clone());
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    if let Some(expected) = expected {
        let matched = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref()
            == Some(&expected);
        rustgit_client::diagnostic!(
            "COPY_PATH format={format:?} files={} bytes={bytes} clipboard_matches={matched}",
            paths.len()
        );
    }
    format!("'{}' has been copied.", paths.preview(format, 256))
}

struct Entry {
    format: Format,
    preview: SharedString,
}
struct CopyPopup {
    ownership: Option<Ownership>,
    owner: WindowHandle<Client>,
    host: (AnyWindowHandle, Option<FocusHandle>),
    paths: Paths,
    entries: Vec<Entry>,
    rows: Vec<usize>,
    cursor: usize,
    focus: FocusHandle,
    pointer: Option<Point<Pixels>>,
    query: String,
    result: Option<String>,
    restore: bool,
    closing: bool,
    diagnostics: bool,
}

impl CopyPopup {
    fn new(
        owner: WindowHandle<Client>,
        paths: Paths,
        parent: isize,
        host: (AnyWindowHandle, Option<FocusHandle>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_window_title("Copy");
        let focus = cx.focus_handle();
        window.focus(&focus);
        let entries: Vec<_> = Format::ALL
            .into_iter()
            .filter(|format| paths.available(*format))
            .map(|format| Entry {
                format,
                preview: paths.preview(format, 2048).into(),
            })
            .collect();
        let rows = (0..entries.len()).collect();
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() && !this.closing {
                this.restore = false;
                this.closing = true;
                window.remove_window();
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner;
            let restore = this.restore;
            let (host, focus) = this.host.clone();
            let result = this.result.take();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, _, cx| {
                    client.copy_paths.window = None;
                    if let Some(result) = result {
                        client.status = result;
                        client.operation_feedback = None;
                    }
                    cx.notify();
                });
                if restore {
                    let _ = host.update(cx, |_, window, _| {
                        window.activate_window();
                        if let Some(focus) = focus {
                            window.focus(&focus);
                        }
                    });
                }
            });
        })
        .detach();
        let diagnostics = std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some();
        if diagnostics {
            rustgit_client::diagnostic!(
                "COPY_POPUP opened files={} entries={}",
                paths.len(),
                entries.len()
            );
        }
        Self {
            ownership: Some(Ownership::popup(window, parent)),
            owner,
            host,
            paths,
            entries,
            rows,
            cursor: 0,
            focus,
            pointer: None,
            query: String::new(),
            result: None,
            restore: true,
            closing: false,
            diagnostics,
        }
    }
    fn choose(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        if self.paths.available(format) {
            self.result = Some(copy(&self.paths, format, self.diagnostics, cx));
            self.close(window);
        }
    }
    fn close(&mut self, window: &mut Window) {
        self.closing = true;
        window.remove_window();
    }
    fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.cursor =
                (self.cursor as isize + delta).rem_euclid(self.rows.len() as isize) as usize;
            cx.notify();
        }
    }
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.query.to_lowercase();
        self.rows = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                entry
                    .format
                    .label()
                    .to_lowercase()
                    .contains(&query)
                    .then_some(index)
            })
            .collect();
        self.cursor = 0;
        if self.diagnostics {
            rustgit_client::diagnostic!(
                "COPY_POPUP search={:?} rows={}",
                self.query,
                self.rows.len()
            );
        }
        cx.notify();
    }
}

impl Render for CopyPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(CHROME))
            .text_color(rgb(0xd1d3d9))
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(20.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .key_context("CopyPaths")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Absolute, window, cx| {
                this.choose(Format::Absolute, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_cursor(1, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.move_cursor(-1, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| {
                this.cursor = 0;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| {
                this.cursor = this.rows.len().saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Accept, window, cx| {
                if let Some(index) = this.rows.get(this.cursor) {
                    this.choose(this.entries[*index].format, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                if this.query.is_empty() {
                    this.close(window);
                } else {
                    this.query.clear();
                    this.refilter(cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.control
                    || event.keystroke.modifiers.alt
                    || event.keystroke.modifiers.platform
                {
                    return;
                }
                if event.keystroke.key == "backspace" {
                    this.query.pop();
                    this.refilter(cx);
                    cx.stop_propagation();
                } else if let Some(text) = &event.keystroke.key_char
                    && !text.chars().any(char::is_control)
                    && this.query.len() + text.len() <= 1024
                {
                    this.query.push_str(text);
                    this.refilter(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .h(px(39.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(15.))
                    .child("Copy"),
            )
            .when(!self.query.is_empty(), |view| {
                view.child(
                    div()
                        .h(px(38.))
                        .flex_shrink_0()
                        .mx(px(7.))
                        .pl(px(15.))
                        .pr(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .border_b_1()
                        .border_color(rgb(0x33353b))
                        .child(icon("search").size(px(12.)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(self.query.clone()),
                        )
                        .child(
                            div()
                                .id("clear-copy-search")
                                .size(px(16.))
                                .child(icon("close").size(px(12.)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.query.clear();
                                    this.refilter(cx);
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(8.))
                    .pb(px(8.))
                    .children(self.rows.iter().enumerate().map(|(position, index)| {
                        let entry = &self.entries[*index];
                        let format = entry.format;
                        div()
                            .flex()
                            .flex_col()
                            .when(
                                position > 0
                                    && matches!(format, Format::ContentRoot)
                                    && self.query.is_empty(),
                                |view| {
                                    view.child(
                                        div().h(px(1.)).my(px(4.)).mx(px(5.)).bg(rgb(0x33353b)),
                                    )
                                },
                            )
                            .child(
                                div()
                                    .id(*index)
                                    .h(px(24.))
                                    .px(px(15.))
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .rounded(px(4.))
                                    .when(position == self.cursor, |view| view.bg(rgb(SELECTED)))
                                    .child(div().flex_shrink_0().child(format.label()))
                                    .when(format == Format::Absolute, |view| {
                                        view.child(div().flex_shrink_0().child("Ctrl+Shift+C"))
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .flex()
                                            .justify_end()
                                            .text_color(rgb(if position == self.cursor {
                                                0xd1d3d9
                                            } else {
                                                MUTED
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(entry.preview.clone()),
                                            ),
                                    )
                                    .on_mouse_move(cx.listener(
                                        move |this, event: &MouseMoveEvent, _, cx| {
                                            if this.pointer != Some(event.position) {
                                                this.pointer = Some(event.position);
                                                if this.cursor != position {
                                                    this.cursor = position;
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
                                            this.choose(format, window, cx)
                                        },
                                    )),
                            )
                    }))
                    .when(self.rows.is_empty(), |view| {
                        view.child(
                            div()
                                .px(px(15.))
                                .text_color(rgb(MUTED))
                                .child("Nothing to show"),
                        )
                    }),
            )
    }
}
