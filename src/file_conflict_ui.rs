use super::*;
use crate::diff_settings_ui::{
    self, Change as SettingsChange, Modes as DiffModes, Settings as DiffSettings,
};
use crate::modal::{Ownership, native_handle};
use rustgit_client::{
    diff_settings::Place,
    editor_file::{Loaded, Version},
    git::GitError,
};

const REDIFF_DELAY: Duration = Duration::from_millis(300);
fn normalize_clipboard(text: String) -> String {
    let Some(mut read) = text.as_bytes().iter().position(|byte| *byte == b'\r') else {
        return text;
    };
    let mut bytes = text.into_bytes();
    let mut write = read;
    while read < bytes.len() {
        let byte = bytes[read];
        bytes[write] = if byte == b'\r' { b'\n' } else { byte };
        read += 1;
        if byte == b'\r' && bytes.get(read) == Some(&b'\n') {
            read += 1;
        }
        write += 1;
    }
    bytes.truncate(write);
    String::from_utf8(bytes).expect("normalizing ASCII line endings preserves UTF-8")
}

#[cfg(test)]
mod clipboard_text_tests {
    use super::normalize_clipboard;

    #[test]
    fn normalization_preserves_unicode_and_reuses_the_input_allocation() {
        for (source, expected) in [
            ("", ""),
            ("α\n🦀\n", "α\n🦀\n"),
            ("α\r\n🦀\r\ntail", "α\n🦀\ntail"),
            ("\r\r\n\r", "\n\n\n"),
            ("α\0\r🦀\n\r\n", "α\0\n🦀\n\n"),
        ] {
            let text = source.to_owned();
            let allocation = text.as_ptr();
            let normalized = normalize_clipboard(text);
            assert_eq!(normalized, expected);
            assert_eq!(normalized.as_ptr(), allocation);
        }
    }
}

fn clipboard_text(cx: &mut App) -> Result<String, String> {
    #[cfg(feature = "native-tests")]
    if let Some(path) = std::env::var_os("RUSTGIT_TEST_CLIPBOARD_FILE") {
        use std::io::Read;
        let mut bytes = Vec::new();
        let file = std::fs::File::open(path)
            .map_err(|error| format!("Cannot open the test clipboard: {error}"))?;
        // CRLF can use twice the normalized editor budget. Keep one extra byte
        // so an oversized test fixture always fails instead of being truncated.
        file.take(2 * rustgit_client::git::DIFF_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("Cannot read the test clipboard: {error}"))?;
        return String::from_utf8(bytes)
            .map_err(|error| format!("Cannot decode the test clipboard: {error}"));
    }
    Ok(cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default())
}
fn subscribe_navigation(
    editor: &Entity<Editor>,
    side: usize,
    window: &mut Window,
    cx: &mut Context<ConflictDiff>,
) -> [Subscription; 3] {
    let focus = editor.read(cx).focus.clone();
    [
        cx.observe(editor, move |this, editor, cx| {
            let row = editor.read(cx).caret_row();
            if this.nav_rows[side] != row {
                this.nav_rows[side] = row;
                cx.notify();
            }
        }),
        cx.on_focus_in(&focus, window, move |this, _, cx| {
            this.last_side = side;
            cx.notify();
        }),
        cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify()),
    ]
}

fn subscribe_diff_actions(
    editor: &Entity<Editor>,
    side: usize,
    cx: &mut Context<ConflictDiff>,
) -> Subscription {
    cx.subscribe(editor, move |_, _, event: &crate::input::DiffAction, cx| {
        let handle = event.window.downcast::<ConflictDiff>();
        let index = event.index;
        let append = event.append;
        cx.defer(move |cx| {
            if let Some(handle) = handle {
                let _ = handle.update(cx, |view, window, cx| {
                    view.apply_difference_from(side, index, append, window, cx)
                });
            }
        });
    })
}

fn subscribe_context(
    editor: &Entity<Editor>,
    side: usize,
    cx: &mut Context<ConflictDiff>,
) -> Subscription {
    cx.subscribe(
        editor,
        move |_, _, event: &crate::input::DiffContextRequested, cx| {
            let handle = event.window.downcast::<ConflictDiff>();
            let position = event.position;
            cx.defer(move |cx| {
                if let Some(handle) = handle {
                    let _ = handle.update(cx, |view, window, cx| {
                        view.open_context(side, position, window, cx)
                    });
                }
            });
        },
    )
}

fn subscribe_folds(
    editor: &Entity<Editor>,
    side: usize,
    cx: &mut Context<ConflictDiff>,
) -> Subscription {
    cx.subscribe(
        editor,
        move |_, _, event: &crate::input::FoldRequested, cx| {
            let owner = cx.entity().downgrade();
            let group = event.group;
            let row = event.row;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |viewer, cx| {
                    if viewer.folding.has_folds() && viewer.layout_current(cx) {
                        let changed = if let Some(row) = row {
                            viewer.folding.reveal(side, row)
                        } else {
                            viewer.folding.expand(group)
                        };
                        if changed {
                            viewer.last_side = side;
                            viewer.project(cx);
                            rustgit_client::diagnostic!(
                                "EDITOR_FOLD_EXPAND side={} group={} caret={:?}",
                                side,
                                group,
                                row
                            );
                            cx.notify();
                        }
                    }
                });
            });
        },
    )
}

actions!(
    file_conflict,
    [
        Accept,
        Cancel,
        Next,
        Previous,
        Difference,
        PreviousDifference,
        NextDifference,
        PrimaryAccept,
        ApplyDiskSelection,
        IgnoreReadonlyApply,
        MenuFirst,
        MenuLast
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("FileConflict && !Editor")),
        KeyBinding::new("space", Accept, Some("FileConflict && !Editor")),
        KeyBinding::new("ctrl-enter", PrimaryAccept, Some("FileConflict")),
        KeyBinding::new("escape", Cancel, Some("FileConflict")),
        KeyBinding::new("tab", Next, Some("FileConflict && !Editor")),
        KeyBinding::new("shift-tab", Previous, Some("FileConflict && !Editor")),
        KeyBinding::new("alt-s", Difference, Some("FileConflict")),
        KeyBinding::new("f7", NextDifference, Some("FileConflictDiff")),
        KeyBinding::new("shift-f7", PreviousDifference, Some("FileConflictDiff")),
        KeyBinding::new("ctrl-alt-r", ApplyDiskSelection, Some("FileConflictDiff")),
        KeyBinding::new("ctrl-alt-a", IgnoreReadonlyApply, Some("FileConflictDiff")),
        KeyBinding::new("down", Next, Some("DiffMenu")),
        KeyBinding::new("up", Previous, Some("DiffMenu")),
        KeyBinding::new("home", MenuFirst, Some("DiffMenu")),
        KeyBinding::new("end", MenuLast, Some("DiffMenu")),
        KeyBinding::new("enter", Accept, Some("DiffMenu")),
        KeyBinding::new("space", Accept, Some("DiffMenu")),
        KeyBinding::new("escape", Cancel, Some("DiffMenu")),
        KeyBinding::new("ctrl-alt-r", ApplyDiskSelection, Some("DiffMenu")),
        KeyBinding::new("ctrl-alt-a", IgnoreReadonlyApply, Some("DiffMenu")),
    ]);
}

pub(super) struct Data {
    pub id: u64,
    pub expected: Arc<Version>,
    pub disk: Arc<Version>,
}

pub(super) fn owner_enabled(window: &Window) -> bool {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(native_handle(window) as _)
            != 0
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        true
    }
}

pub(super) fn open(
    data: Data,
    path: PathBuf,
    window: &mut Window,
    cx: &mut Context<Client>,
) -> gpui::Result<WindowHandle<FileConflict>> {
    let owner = window
        .window_handle()
        .downcast::<Client>()
        .expect("the main client window");
    let parent = native_handle(window);
    let path = path.to_string_lossy().into_owned();
    #[cfg(windows)]
    let path = path.replace('/', "\\");
    let message = format!("Changes have been made to '{path}' in memory and on disk.");
    let font = font("Inter");
    let run = TextRun {
        len: message.len(),
        font,
        color: rgb(TEXT).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let measured = window
        .text_system()
        .shape_line(message.clone().into(), px(13.), &[run], None)
        .width;
    let available = window
        .display(cx)
        .map_or(px(1400.), |display| display.bounds().size.width - px(40.));
    let dimensions = size((measured + px(58.)).max(px(610.)).min(available), px(126.));
    let bounds = Bounds::new(
        window.bounds().center() - point(dimensions.width / 2., dimensions.height / 2.),
        dimensions,
    );
    cx.open_window(
        options("File Cache Conflict".into(), bounds, false),
        |window, cx| cx.new(|cx| FileConflict::new(owner, parent, data, path, message, window, cx)),
    )
}

fn options(title: String, bounds: Bounds<Pixels>, resizable: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        is_minimizable: false,
        is_resizable: resizable,
        ..Default::default()
    }
}

pub(super) struct FileConflict {
    ownership: Option<Ownership>,
    owner: WindowHandle<Client>,
    data: Option<Data>,
    path: String,
    message: String,
    focus: FocusHandle,
    controls: [FocusHandle; 3],
    loading: bool,
    error: Option<String>,
    diff: Option<WindowHandle<ConflictDiff>>,
}

impl FileConflict {
    fn new(
        owner: WindowHandle<Client>,
        parent: isize,
        data: Data,
        path: String,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls: [FocusHandle; 3] = std::array::from_fn(|_| cx.focus_handle());
        window.focus(&controls[0]);
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        let view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            view.upgrade().is_none_or(|entity| {
                let dialog = entity.read(cx);
                !dialog.loading && dialog.diff.is_none()
            })
        });
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner;
            let data = this.data.take();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, window, cx| {
                    if let Some(data) = data {
                        client.keep_editor_memory(data, cx);
                    } else {
                        client.editor_conflict_closed(cx);
                    }
                    window.activate_window();
                });
            });
        })
        .detach();
        rustgit_client::diagnostic!("EDITOR_CONFLICT opened id={}", data.id);
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            data: Some(data),
            path,
            message,
            focus: cx.focus_handle(),
            controls,
            loading: false,
            error: None,
            diff: None,
        }
    }

    fn select(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.diff.is_some() {
            return;
        }
        let current = self
            .controls
            .iter()
            .position(|focus| focus.is_focused(window))
            .unwrap_or(0);
        window.focus(&self.controls[(current as isize + delta).rem_euclid(3) as usize]);
        cx.notify();
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.diff.is_some() {
            return;
        }
        if self.controls[2].is_focused(window) {
            self.show_diff(window, cx);
            return;
        }
        if self.controls[1].is_focused(window) {
            window.remove_window();
            return;
        }
        let Some(data) = &self.data else {
            return;
        };
        let id = data.id;
        let expected = data.expected.clone();
        self.loading = true;
        self.error = None;
        let submitted = self
            .owner
            .update(cx, |client, _, cx| {
                client.load_editor_conflict(id, expected, cx)
            })
            .unwrap_or(false);
        if !submitted {
            self.loading = false;
            self.error =
                Some("The file cannot load yet. Try Load File System Changes again.".into());
        }
        cx.notify();
    }

    pub(super) fn loaded(
        &mut self,
        id: u64,
        result: Result<(), GitError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.data.as_ref().is_none_or(|data| data.id != id) {
            return;
        }
        self.loading = false;
        match result {
            Ok(()) => {
                self.data = None;
                window.remove_window();
            }
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn show_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.diff.is_some() {
            return;
        }
        let Some(data) = &self.data else {
            return;
        };
        let id = data.id;
        let disk = data.disk.clone();
        let expected = data.expected.clone();
        let Some(document) = self
            .owner
            .update(cx, |client, _, cx| {
                client.editor_conflict_document(id, &expected, cx)
            })
            .ok()
            .flatten()
        else {
            self.error = Some(
                "The open file changed. Close this question and review the file again.".into(),
            );
            cx.notify();
            return;
        };
        let parent = native_handle(window);
        let owner = window
            .window_handle()
            .downcast::<Self>()
            .expect("the file conflict window");
        let bounds = Bounds::new(
            window.bounds().center() - point(px(398.), px(199.)),
            size(px(796.), px(398.)),
        );
        let title = format!("File Cache Conflict {}", self.path);
        match cx.open_window(options(title.clone(), bounds, true), |window, cx| {
            cx.new(|cx| ConflictDiff::new(owner, parent, title, id, document, window, cx))
        }) {
            Ok(handle) => {
                self.diff = Some(handle);
                if !self
                    .owner
                    .update(cx, |client, _, cx| {
                        client.request_editor_conflict_diff(id, disk, cx)
                    })
                    .unwrap_or(false)
                {
                    let _ = handle.update(cx, |dialog, window, cx| {
                        dialog.receive(
                            0,
                            Err(GitError(
                                "The comparison cannot start yet. Use Refresh Comparison to try again."
                                    .into(),
                            )),
                            window,
                            cx,
                        )
                    });
                }
            }
            Err(error) => self.error = Some(format!("Cannot show the difference: {error}")),
        }
        cx.notify();
    }

    pub(super) fn receive_diff(
        &mut self,
        id: u64,
        revision: u64,
        document: Result<(Option<Loaded>, rustgit_client::diff_scroll::Comparison), GitError>,
        cx: &mut Context<Self>,
    ) {
        if self.data.as_ref().is_some_and(|data| data.id == id)
            && let Some(handle) = self.diff
        {
            let result = document.map(|(disk, document)| {
                let text = disk.map(|disk| {
                    self.error = None;
                    if let Some(data) = &mut self.data {
                        data.disk = Arc::new(disk.version);
                    }
                    disk.text
                });
                (text, document)
            });
            let _ = handle.update(cx, |dialog, window, cx| {
                dialog.receive(revision, result, window, cx)
            });
        }
    }
}

fn titlebar(title: String) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(40.))
        .px(px(12.))
        .pr(px(46.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(icon("app-logo"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(title),
        )
}

impl Render for FileConflict {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = !self.loading && self.diff.is_none();
        let mut buttons = div().flex().gap(px(12.));
        for (index, label) in [
            "Load File System Changes",
            "Keep Memory Changes",
            "Show Difference",
        ]
        .into_iter()
        .enumerate()
        {
            buttons = buttons.child(
                button(label)
                    .track_focus(&self.controls[index])
                    .bg(rgb(if index == 0 { 0x3574f0 } else { 0x191a1c }))
                    .text_color(rgb(if index == 0 { 0xffffff } else { TEXT }))
                    .border_color(rgb(if self.controls[index].is_focused(window) {
                        0x4b83ef
                    } else {
                        0x40434a
                    }))
                    .opacity(if enabled { 1. } else { 0.5 })
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if matches!(event, ClickEvent::Mouse(_)) && !this.loading {
                            window.focus(&this.controls[index]);
                            this.accept(window, cx);
                        }
                    })),
            );
        }
        div()
            .size_full()
            .relative()
            .bg(rgb(0x191a1c))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("FileConflict")
            .child(crate::modal::drag_region())
            .child(titlebar("File Cache Conflict".into()))
            .child(
                div().absolute().right(px(8.)).top(px(8.)).child(
                    tool("close", "Close")
                        .opacity(if enabled { 1. } else { 0.5 })
                        .on_click(cx.listener(|this, event, window, _| {
                            if matches!(event, ClickEvent::Mouse(_))
                                && !this.loading
                                && this.diff.is_none()
                            {
                                window.remove_window();
                            }
                        })),
                ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(50.))
                    .left(px(14.))
                    .right(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        img(ImageSource::Resource(Resource::Embedded(
                            "question-dialog".into(),
                        )))
                        .size(px(24.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(self.message.clone()),
                    ),
            )
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    div()
                        .absolute()
                        .left(px(14.))
                        .right(px(14.))
                        .top(px(74.))
                        .text_color(rgb(0xf2a6a6))
                        .text_size(px(11.))
                        .text_ellipsis()
                        .child(error),
                )
            })
            .child(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .right(px(14.))
                    .child(buttons),
            )
            .on_action(cx.listener(|this, _: &Accept, window, cx| this.accept(window, cx)))
            .on_action(cx.listener(|this, _: &PrimaryAccept, window, cx| {
                window.focus(&this.controls[0]);
                this.accept(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, _| {
                if !this.loading && this.diff.is_none() {
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(|this, _: &Next, window, cx| this.select(1, window, cx)))
            .on_action(cx.listener(|this, _: &Previous, window, cx| this.select(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Difference, window, cx| this.show_diff(window, cx)))
    }
}

fn comparison_divider(
    disk: Entity<Editor>,
    memory: Entity<Editor>,
    blocks: Arc<[rustgit_client::diff_scroll::Block]>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let (Some((left, left_offset, line_height)), Some((right, right_offset, _))) = (
                disk.read(cx).diff_geometry(),
                memory.read(cx).diff_geometry(),
            ) else {
                return;
            };
            let top = left.top().max(right.top()).max(bounds.top());
            let bottom = left.bottom().min(right.bottom()).min(bounds.bottom());
            if top >= bottom {
                return;
            }
            let mask = ContentMask {
                bounds: Bounds::new(
                    point(bounds.left(), top),
                    size(bounds.size.width, bottom - top),
                ),
            };
            window.with_content_mask(Some(mask), |window| {
                let base = [left.top() + left_offset, right.top() + right_offset];
                let first = [
                    disk.read(cx)
                        .logical_row_at_visual(((top - base[0]) / line_height).max(0.) as usize),
                    memory
                        .read(cx)
                        .logical_row_at_visual(((top - base[1]) / line_height).max(0.) as usize),
                ];
                let begin = blocks
                    .partition_point(|block| block.end[0] < first[0] && block.end[1] < first[1]);
                for (index, block) in blocks.iter().enumerate().skip(begin) {
                    let left_bounds = disk.read(cx).block_visual_bounds(block, index, 0);
                    let right_bounds = memory.read(cx).block_visual_bounds(block, index, 1);
                    let start = [
                        base[0] + line_height * left_bounds.start as f32,
                        base[1] + line_height * right_bounds.start as f32,
                    ];
                    if start[0] > bottom && start[1] > bottom {
                        break;
                    }
                    let end = [
                        base[0] + line_height * left_bounds.end as f32 + px(1.),
                        base[1] + line_height * right_bounds.end as f32 + px(1.),
                    ];
                    let x1 = bounds.left();
                    let x2 = bounds.right();
                    let width = bounds.size.width;
                    let mut path = PathBuilder::fill();
                    path.move_to(point(x1, start[0]));
                    path.cubic_bezier_to(
                        point(x2, start[1]),
                        point(x1 + width * 0.3, start[0]),
                        point(x1 + width * 0.7, start[1]),
                    );
                    path.line_to(point(x2, end[1]));
                    path.cubic_bezier_to(
                        point(x1, end[0]),
                        point(x1 + width * 0.7, end[1]),
                        point(x1 + width * 0.3, end[0]),
                    );
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgb(block.color()));
                    }
                }
            });
        },
    )
    .w(px(24.))
    .h_full()
    .flex_shrink_0()
}

struct ConflictDiff {
    ownership: Option<Ownership>,
    owner: WindowHandle<FileConflict>,
    id: u64,
    memory: Entity<Editor>,
    disk: Option<Entity<Editor>>,
    _changes: Subscription,
    _limit: Subscription,
    _memory_scroll: Subscription,
    disk_scroll: Option<Subscription>,
    disk_action: Option<Subscription>,
    disk_contexts: Option<[Subscription; 5]>,
    _contexts: Vec<Subscription>,
    menu: Option<WindowHandle<DiffMenu>>,
    modes: DiffModes,
    settings: Entity<DiffSettings>,
    nav_rows: [usize; 2],
    navigation: Option<[bool; 2]>,
    folding: rustgit_client::diff_folding::Model,
    last_side: usize,
    scroll_map: rustgit_client::diff_scroll::Map,
    layout_revision: u64,
    revision: u64,
    pending: bool,
    in_flight: bool,
    debounce: Option<Task<()>>,
    busy_delay: Option<Task<()>>,
    busy_visible: bool,
    blocks: Arc<[rustgit_client::diff_scroll::Block]>,
    notice: Option<String>,
    focus: FocusHandle,
    controls: [FocusHandle; 2],
    title: String,
    error: Option<String>,
    keep: bool,
    clipboard: Option<ClipboardSession>,
    child: Option<WindowHandle<ConflictDiff>>,
}

struct ClipboardSession {
    parent: WindowHandle<ConflictDiff>,
    source_side: usize,
    repository: Repository,
    right_title: String,
    source_title: String,
    file_name: Option<String>,
    left_revision: u64,
    layout_left_revision: u64,
    cancel: Option<rustgit_client::cancellation::Cancellation>,
    task: Option<Task<()>>,
    native_window: isize,
}

struct ClipboardInput {
    owner: WindowHandle<FileConflict>,
    parent: WindowHandle<ConflictDiff>,
    native_parent: isize,
    source_side: usize,
    id: u64,
    document: crate::input::DocumentHandle,
    text: String,
    lease: rustgit_client::editor_file::Lease,
    repository: Repository,
    source_title: String,
    file_name: Option<String>,
    selected: bool,
    line: usize,
}

impl ConflictDiff {
    fn layout_current(&self, cx: &App) -> bool {
        self.layout_revision == self.memory.read(cx).revision()
            && self.clipboard.as_ref().is_none_or(|clip| {
                self.disk
                    .as_ref()
                    .is_some_and(|disk| clip.layout_left_revision == disk.read(cx).revision())
            })
    }

    fn place(&self) -> Place {
        if self.clipboard.is_some() {
            Place::Blank
        } else {
            Place::Default
        }
    }
    fn store_mode(&self, change: SettingsChange, cx: &mut App) {
        self.settings
            .update(cx, |settings, cx| settings.change(change, cx));
    }
    fn sync_settings(&mut self, cx: &mut Context<Self>) {
        let modes = self.settings.read(cx).modes(self.place());
        let realign = self.modes.aligned != modes.aligned;
        self.modes.aligned = modes.aligned;
        self.modes.sync = modes.sync;
        self.modes.collapsed = modes.collapsed;
        // Collapse changes the shared default. Only the action's own viewer
        // expands/collapses its existing regions, as ToggleExpandByDefaultAction does.
        if realign && self.layout_current(cx) {
            self.project(cx);
        }
        rustgit_client::diagnostic!(
            "EDITOR_DIFF_SETTINGS place={:?} aligned={} sync={} collapsed_default={}",
            self.place(),
            self.modes.aligned,
            self.modes.sync,
            self.modes.collapsed
        );
        cx.notify();
    }

    fn new_clipboard(input: ClipboardInput, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = input.document.language();
        let title = input.file_name.as_ref().map_or_else(
            || "Clipboard vs Editor".to_string(),
            |name| format!("Clipboard vs {name}"),
        );
        window.set_window_title(&title);
        let mut viewer = Self::new(
            input.owner,
            input.native_parent,
            title,
            input.id,
            input.document,
            window,
            cx,
        );
        viewer.busy_delay.take();
        viewer.busy_visible = false;
        viewer.in_flight = false;
        viewer.pending = true;
        let left = cx.new(|cx| {
            Editor::file(input.text, false, cx)
                .with_language(language)
                .with_budget(input.lease)
                .with_line_numbers()
                .with_scroll_events()
                .with_diff_side(0)
        });
        let left_revision = left.read(cx).revision();
        viewer.clipboard = Some(ClipboardSession {
            parent: input.parent,
            source_side: input.source_side,
            repository: input.repository,
            right_title: if input.selected {
                format!("Selection from {}", input.source_title)
            } else {
                input.source_title.clone()
            },
            source_title: input.source_title,
            file_name: input.file_name,
            left_revision,
            layout_left_revision: u64::MAX,
            cancel: None,
            task: None,
            native_window: native_handle(window),
        });
        viewer.modes = viewer.settings.read(cx).modes(Place::Blank);
        viewer.disk_scroll = Some(
            cx.subscribe(&left, |this, _, event: &crate::input::Scrolled, cx| {
                this.sync_scroll(0, event, cx)
            }),
        );
        viewer.disk_action = Some(subscribe_diff_actions(&left, 0, cx));
        viewer._contexts.push(subscribe_context(&left, 0, cx));
        viewer
            ._contexts
            .extend(subscribe_navigation(&left, 0, window, cx));
        viewer._contexts.push(subscribe_folds(&left, 0, cx));
        viewer._contexts.push(cx.observe(&left, |this, editor, cx| {
            let revision = editor.read(cx).revision();
            let Some(clip) = &mut this.clipboard else {
                return;
            };
            if revision != clip.left_revision {
                clip.left_revision = revision;
                if !editor.read(cx).has_projection() && this.memory.read(cx).has_projection() {
                    this.memory
                        .update(cx, |editor, cx| editor.set_projection(None, cx));
                }
                this.last_side = 0;
                this.pending = true;
                this.error = None;
                this.disable_actions(cx);
                this.cancel_current(cx);
                this.schedule(cx);
            }
        }));
        viewer._contexts.push(cx.subscribe(
            &left,
            |this, _, _: &crate::input::LimitReached, cx| {
                this.error =
                    Some("The editor text limit is 2 MiB per file and 16 MiB in total.".into());
                cx.notify();
            },
        ));
        viewer
            ._contexts
            .push(subscribe_diff_actions(&viewer.memory, 1, cx));
        viewer.disk = Some(left);
        viewer
            .memory
            .update(cx, |editor, cx| editor.caret_to_row(input.line, cx));
        let memory = viewer.memory.clone();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |_, cx| {
                memory.update(cx, |editor, cx| {
                    let row = editor.caret_row();
                    editor.scroll_to_row(row, cx);
                })
            });
            window.refresh();
        });
        window.focus(&viewer.memory.read(cx).focus);
        rustgit_client::diagnostic!(
            "EDITOR_CLIPBOARD opened hwnd={} selected={} source_side={} right_readonly={}",
            native_handle(window),
            input.selected,
            input.source_side,
            viewer.memory.read(cx).is_read_only()
        );
        viewer.submit(cx);
        viewer
    }

    fn open_clipboard(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.child.is_some() {
            return;
        }
        let Some(source) = (if side == 0 {
            self.disk.as_ref()
        } else {
            Some(&self.memory)
        }) else {
            return;
        };
        let source = source.read(cx);
        let selected = source.has_selection();
        let document = match source.selection_document() {
            Ok(document) => document,
            Err(_) => {
                self.error = Some("Invalid selection range".into());
                cx.notify();
                return;
            }
        };
        let line = source.caret_row();
        let text = normalize_clipboard(match clipboard_text(cx) {
            Ok(text) => text,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        });
        if text.len() > rustgit_client::git::DIFF_LIMIT {
            rustgit_client::diagnostic!(
                "EDITOR_CLIPBOARD rejected reason=text_limit bytes={}",
                text.len()
            );
            self.error = Some("The clipboard text exceeds the 2 MiB editor limit.".into());
            cx.notify();
            return;
        }
        let metadata = self
            .owner
            .update(cx, |dialog, _, cx| {
                let path = PathBuf::from(&dialog.path);
                dialog
                    .owner
                    .update(cx, |client, _, _| {
                        client.repo.clone().and_then(|repo| {
                            client
                                .reserve_comparison_text(text.len())
                                .map(|lease| (repo, lease, path))
                        })
                    })
                    .ok()
                    .flatten()
            })
            .ok()
            .flatten();
        let Some((repository, lease, path)) = metadata else {
            self.error = Some("The comparison exceeds the 16 MiB editor text budget.".into());
            cx.notify();
            return;
        };
        let (source_title, file_name) = if side == 1 {
            if let Some(clip) = &self.clipboard {
                (clip.source_title.clone(), clip.file_name.clone())
            } else {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned());
                let title = name.as_ref().map_or_else(
                    || "Editor".into(),
                    |name| {
                        path.parent().map_or_else(
                            || name.clone(),
                            |parent| format!("{name} ({})", parent.display()),
                        )
                    },
                );
                (title, name)
            }
        } else {
            ("Editor".into(), None)
        };
        let parent = window
            .window_handle()
            .downcast::<Self>()
            .expect("the comparison window");
        let input = ClipboardInput {
            owner: self.owner,
            parent,
            native_parent: native_handle(window),
            source_side: side,
            id: self.id,
            document,
            text,
            lease,
            repository,
            source_title,
            file_name,
            selected,
            line,
        };
        let bounds = Bounds::new(
            window.bounds().origin + point(px(24.), px(24.)),
            window.bounds().size,
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                is_minimizable: false,
                is_movable: true,
                is_resizable: true,
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Self::new_clipboard(input, window, cx)),
        ) {
            Ok(child) => self.child = Some(child),
            Err(error) => {
                self.error = Some(format!("Cannot open the clipboard comparison: {error}"))
            }
        }
        cx.notify();
    }

    fn submit_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(left) = &self.disk else {
            return;
        };
        let snapshot = |editor: &Editor| {
            editor.view_snapshot().unwrap_or_else(|_| {
                rustgit_client::editor_fragment::Snapshot::whole(Arc::new(editor.text_owned()))
            })
        };
        let before = snapshot(left.read(cx));
        let after = snapshot(self.memory.read(cx));
        let revisions = [left.read(cx).revision(), self.memory.read(cx).revision()];
        let clip = self.clipboard.as_mut().expect("the clipboard session");
        let cancel = rustgit_client::cancellation::Cancellation::new();
        clip.cancel = Some(cancel.clone());
        let repository = clip.repository.clone();
        self.pending = false;
        self.in_flight = true;
        self.start_busy_delay(cx);
        let task = cx
            .background_executor()
            .spawn(async move { cancel.run(|| repository.compare_editor_views(&before, &after)) });
        let completion = cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.in_flight = false;
                this.busy_delay.take();
                this.busy_visible = false;
                let Some(clip) = &mut this.clipboard else {
                    return;
                };
                clip.task.take();
                let cancelled = clip
                    .cancel
                    .take()
                    .is_some_and(|cancel| cancel.is_cancelled());
                let fresh = this
                    .disk
                    .as_ref()
                    .is_some_and(|left| left.read(cx).revision() == revisions[0])
                    && this.memory.read(cx).revision() == revisions[1];
                if !cancelled && fresh {
                    match result {
                        Ok(document) => {
                            this.clipboard.as_mut().unwrap().layout_left_revision = revisions[0];
                            this.error = None;
                            this.layout(document, cx);
                            if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                                for (side, editor) in [this.disk.as_ref().unwrap(), &this.memory]
                                    .into_iter()
                                    .enumerate()
                                {
                                    let text = editor.read(cx).text();
                                    let hash: String = rustgit_client::editor_file::hash(&text)
                                        .iter()
                                        .map(|byte| format!("{byte:02x}"))
                                        .collect();
                                    rustgit_client::diagnostic!(
                                        "EDITOR_CLIPBOARD text hwnd={} side={} bytes={} sha256={}",
                                        this.clipboard.as_ref().unwrap().native_window,
                                        side,
                                        text.len(),
                                        hash
                                    );
                                }
                            }
                            rustgit_client::diagnostic!(
                                "EDITOR_CLIPBOARD diff_ready left={} right={} changes={} hwnd={}",
                                revisions[0],
                                revisions[1],
                                this.blocks.len(),
                                this.clipboard.as_ref().unwrap().native_window
                            );
                        }
                        Err(error) => this.error = Some(error.0),
                    }
                } else {
                    this.pending = true;
                }
                if this.pending && this.debounce.is_none() {
                    this.submit(cx);
                }
                cx.notify();
            });
        });
        self.clipboard.as_mut().unwrap().task = Some(completion);
    }

    fn disable_actions(&mut self, cx: &mut Context<Self>) {
        if let Some(disk) = &self.disk {
            disk.update(cx, |editor, cx| editor.set_diff_actions(false, cx));
        }
        self.memory
            .update(cx, |editor, cx| editor.set_diff_actions(false, cx));
    }
    fn new(
        owner: WindowHandle<FileConflict>,
        parent: isize,
        title: String,
        id: u64,
        document: crate::input::DocumentHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls: [FocusHandle; 2] = std::array::from_fn(|_| cx.focus_handle());
        window.focus(&controls[0]);
        let original = document.clone();
        let memory = cx.new(|cx| {
            Editor::from_document(document, cx)
                .with_line_numbers()
                .with_scroll_events()
                .with_diff_side(1)
        });
        let memory_scroll = cx.subscribe(&memory, |this, _, event: &crate::input::Scrolled, cx| {
            this.sync_scroll(1, event, cx);
        });
        rustgit_client::diagnostic!(
            "EDITOR_CONFLICT linked_document id={} shared={}",
            id,
            original.same_document(&memory.read(cx).document())
        );
        let revision = memory.read(cx).revision();
        let mut contexts = vec![
            subscribe_context(&memory, 1, cx),
            subscribe_folds(&memory, 1, cx),
        ];
        let settings = diff_settings_ui::shared(cx);
        let modes = settings.read(cx).modes(Place::Default);
        contexts.push(cx.observe(&settings, |this, _, cx| this.sync_settings(cx)));
        contexts.extend(subscribe_navigation(&memory, 1, window, cx));
        let changes = cx.observe(&memory, |this, editor, cx| {
            let revision = editor.read(cx).revision();
            if revision != this.revision {
                if let Some(disk) = &this.disk {
                    disk.update(cx, |editor, cx| editor.set_diff_actions(false, cx));
                    if disk.read(cx).has_projection() && !editor.read(cx).has_projection() {
                        disk.update(cx, |editor, cx| editor.set_projection(None, cx));
                    }
                }
                rustgit_client::diagnostic!("EDITOR_CONFLICT memory_changed revision={revision}");
                this.last_side = 1;
                this.revision = revision;
                if this.clipboard.is_some() {
                    this.disable_actions(cx);
                }
                this.pending = true;
                this.error = None;
                this.cancel_current(cx);
                this.schedule(cx);
            }
        });
        let limit = cx.subscribe(&memory, |this, _, _: &crate::input::LimitReached, cx| {
            this.error =
                Some("The editor text limit is 2 MiB per file and 16 MiB in total.".into());
            cx.notify();
        });
        for handle in &controls {
            cx.on_focus_in(handle, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(handle, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            if let Some(child) = this.child.take() {
                let _ = child.update(cx, |_, window, _| window.remove_window());
            }
            if let Some(menu) = this.menu.take() {
                let _ = menu.update(cx, |_, window, _| window.remove_window());
            }
            this.debounce.take();
            this.busy_delay.take();
            this.ownership.take();
            if let Some(mut clipboard) = this.clipboard.take() {
                if let Some(cancel) = clipboard.cancel.take() {
                    cancel.cancel();
                }
                clipboard.task.take();
                cx.defer(move |cx| {
                    let _ = clipboard.parent.update(cx, |viewer, window, cx| {
                        viewer.child = None;
                        window.activate_window();
                        let editor = if clipboard.source_side == 0 {
                            viewer.disk.as_ref()
                        } else {
                            Some(&viewer.memory)
                        };
                        if let Some(editor) = editor {
                            window.focus(&editor.read(cx).focus);
                        }
                        cx.notify();
                    });
                });
                return;
            }
            let owner = this.owner;
            let keep = this.keep;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |dialog, window, cx| {
                    let _ = dialog
                        .owner
                        .update(cx, |client, _, _| client.cancel_editor_conflict_diff());
                    dialog.diff = None;
                    if keep {
                        window.remove_window();
                    } else {
                        window.activate_window();
                        window.focus(&dialog.controls[2]);
                        cx.notify();
                    }
                });
            });
        })
        .detach();
        let mut dialog = Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            id,
            memory,
            disk: None,
            _changes: changes,
            _limit: limit,
            _memory_scroll: memory_scroll,
            disk_scroll: None,
            disk_action: None,
            disk_contexts: None,
            _contexts: contexts,
            menu: None,
            modes,
            settings,
            nav_rows: [0; 2],
            navigation: None,
            folding: rustgit_client::diff_folding::Model::default(),
            last_side: 1,
            scroll_map: rustgit_client::diff_scroll::Map::default(),
            layout_revision: revision,
            revision,
            pending: false,
            in_flight: true,
            debounce: None,
            busy_delay: None,
            busy_visible: false,
            blocks: Arc::from([]),
            notice: None,
            focus: cx.focus_handle(),
            controls,
            title,
            error: None,
            keep: false,
            clipboard: None,
            child: None,
        };
        dialog.start_busy_delay(cx);
        let viewer = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            viewer
                .upgrade()
                .is_none_or(|viewer| viewer.read(cx).child.is_none())
        });
        dialog
    }

    fn start_busy_delay(&mut self, cx: &mut Context<Self>) {
        self.busy_delay.take();
        self.busy_visible = false;
        let timer = cx.background_executor().timer(REDIFF_DELAY);
        self.busy_delay = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.busy_delay = None;
                if this.in_flight {
                    this.busy_visible = true;
                    cx.notify();
                }
            });
        }));
    }

    fn cancel_current(&mut self, cx: &mut Context<Self>) {
        if let Some(clip) = &self.clipboard {
            if let Some(cancel) = &clip.cancel {
                cancel.cancel();
            }
            self.busy_delay.take();
            self.busy_visible = false;
            return;
        }
        if !self.in_flight {
            return;
        }
        self.in_flight = false;
        self.busy_delay.take();
        self.busy_visible = false;
        let _ = self.owner.update(cx, |dialog, _, cx| {
            let _ = dialog
                .owner
                .update(cx, |client, _, _| client.cancel_editor_conflict_diff());
        });
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.debounce.take();
        let timer = cx.background_executor().timer(REDIFF_DELAY);
        self.debounce = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.debounce = None;
                this.submit(cx);
            });
        }));
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.in_flight || !self.pending {
            return;
        }
        if self.clipboard.is_some() {
            self.submit_clipboard(cx);
            return;
        }
        let disk = self.disk.as_ref().map(|disk| disk.read(cx).snapshot());
        let memory = self.memory.read(cx).snapshot();
        let revision = self.memory.read(cx).revision();
        self.pending = false;
        self.in_flight = true;
        self.start_busy_delay(cx);
        let id = self.id;
        let sent = self
            .owner
            .update(cx, |dialog, _, cx| {
                if let Some(disk) = disk {
                    dialog
                        .owner
                        .update(cx, |client, _, cx| {
                            client.refresh_editor_conflict_diff(id, disk, memory, revision, cx)
                        })
                        .unwrap_or(false)
                } else if let Some(data) = &dialog.data {
                    let disk = data.disk.clone();
                    dialog
                        .owner
                        .update(cx, |client, _, cx| {
                            client.request_editor_conflict_diff(id, disk, cx)
                        })
                        .unwrap_or(false)
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if !sent {
            self.in_flight = false;
            self.busy_delay.take();
            self.busy_visible = false;
            self.pending = true;
            self.error = Some(
                "The comparison cannot update yet. Use Refresh Comparison to try again.".into(),
            );
        }
        cx.notify();
    }

    fn receive(
        &mut self,
        revision: u64,
        result: Result<(Option<String>, rustgit_client::diff_scroll::Comparison), GitError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.in_flight = false;
        self.busy_delay.take();
        self.busy_visible = false;
        match result {
            Ok((disk, document)) => {
                self.error = None;
                if let Some(text) = disk {
                    let language = self.memory.read(cx).document().language();
                    let disk = cx.new(|cx| {
                        Editor::file(text, true, cx)
                            .with_language(language)
                            .with_line_numbers()
                            .with_scroll_events()
                            .with_diff_side(0)
                    });
                    self.disk_scroll = Some(cx.subscribe(
                        &disk,
                        |this, _, event: &crate::input::Scrolled, cx| {
                            this.sync_scroll(0, event, cx);
                        },
                    ));
                    self.disk_action = Some(subscribe_diff_actions(&disk, 0, cx));
                    let [caret, focus_in, focus_out] = subscribe_navigation(&disk, 0, window, cx);
                    self.disk_contexts = Some([
                        subscribe_context(&disk, 0, cx),
                        subscribe_folds(&disk, 0, cx),
                        caret,
                        focus_in,
                        focus_out,
                    ]);
                    self.disk = Some(disk);
                }
                if revision == self.memory.read(cx).revision() {
                    self.layout(document, cx);
                    rustgit_client::diagnostic!(
                        "EDITOR_CONFLICT diff_ready revision={} changes={}",
                        revision,
                        self.blocks.len()
                    );
                } else {
                    self.pending = true;
                }
            }
            Err(error) => {
                rustgit_client::diagnostic!("EDITOR_CONFLICT diff_error message={error}");
                self.error = Some(error.to_string());
            }
        }
        if self.pending && self.debounce.is_none() {
            self.submit(cx);
        }
        cx.notify();
    }

    fn layout(
        &mut self,
        document: rustgit_client::diff_scroll::Comparison,
        cx: &mut Context<Self>,
    ) {
        self.layout_revision = self.memory.read(cx).revision();
        self.scroll_map = document.map;
        self.notice = if document.truncated {
            Some("The preview reached its size limit.".into())
        } else if document.binary {
            Some("Binary files are different".into())
        } else {
            None
        };
        self.blocks = self.scroll_map.blocks().collect();
        self.folding.update(
            &self.blocks,
            [
                self.disk
                    .as_ref()
                    .map_or(1, |editor| editor.read(cx).line_count()),
                self.memory.read(cx).line_count(),
            ],
            self.modes.collapsed,
        );
        if self.folding.has_folds() {
            let row = if self.last_side == 0 {
                self.disk
                    .as_ref()
                    .map_or(0, |editor| editor.read(cx).caret_row())
            } else {
                self.memory.read(cx).caret_row()
            };
            self.folding.reveal(self.last_side, row);
        }
        if let Some(disk) = &self.disk {
            let revisions = [disk.read(cx).revision(), self.layout_revision];
            let left_actions = !self.memory.read(cx).is_read_only();
            let right_actions = !disk.read(cx).is_read_only();
            disk.update(cx, |editor, cx| {
                editor.set_diff_blocks(
                    self.blocks.clone(),
                    self.memory.downgrade(),
                    revisions,
                    left_actions,
                    cx,
                )
            });
            self.memory.update(cx, |editor, cx| {
                editor.set_diff_blocks(
                    self.blocks.clone(),
                    disk.downgrade(),
                    revisions,
                    right_actions,
                    cx,
                )
            });
        }
        self.project(cx);
    }

    fn project(&mut self, cx: &mut Context<Self>) {
        let Some(disk) = &self.disk else {
            return;
        };
        if self.modes.aligned || self.folding.has_folds() {
            let counts = [
                disk.read(cx).line_count(),
                self.memory.read(cx).line_count(),
            ];
            let [left, right] = if self.modes.aligned {
                rustgit_client::diff_projection::Projection::aligned(&self.blocks, counts)
            } else {
                counts.map(rustgit_client::diff_projection::Projection::identity)
            };
            let left = left.with_folds(self.folding.regions(0));
            let right = right.with_folds(self.folding.regions(1));
            disk.update(cx, |editor, cx| {
                editor.set_projection(Some(Arc::new(left)), cx)
            });
            self.memory.update(cx, |editor, cx| {
                editor.set_projection(Some(Arc::new(right)), cx)
            });
        } else {
            if disk.read(cx).has_projection() {
                disk.update(cx, |editor, cx| editor.set_projection(None, cx));
            }
            if self.memory.read(cx).has_projection() {
                self.memory
                    .update(cx, |editor, cx| editor.set_projection(None, cx));
            }
        }
        if self.modes.aligned {
            let y = if self.last_side == 0 {
                disk.read(cx).scroll_offset().y
            } else {
                self.memory.read(cx).scroll_offset().y
            };
            let peer = if self.last_side == 0 {
                self.memory.clone()
            } else {
                disk.clone()
            };
            peer.update(cx, |editor, cx| editor.scroll_after_layout(y, cx));
        }
    }

    fn open_context(
        &mut self,
        side: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.is_some() {
            return;
        }
        let Some(disk) = &self.disk else {
            return;
        };
        self.last_side = side;
        let editor = if side == 0 { disk } else { &self.memory };
        let lines = editor.read(cx).selected_diff_lines();
        let fresh = self.layout_current(cx);
        let target = self.transfer_target(side, cx);
        let selected = fresh
            && (editor.read(cx).has_selection()
                || self.blocks.iter().any(|block| block.selected(side, &lines)));
        let entries = vec![
            DiffMenuItem {
                action: DiffMenuAction::Accept,
                enabled: selected && target.is_some(),
                checked: false,
            },
            DiffMenuItem {
                action: DiffMenuAction::Append,
                enabled: selected && target.is_some(),
                checked: false,
            },
            DiffMenuItem {
                action: DiffMenuAction::Clipboard,
                enabled: self.child.is_none(),
                checked: false,
            },
            DiffMenuItem {
                action: DiffMenuAction::Collapse,
                enabled: fresh && self.notice.is_none(),
                checked: self.settings.read(cx).modes(self.place()).collapsed,
            },
            DiffMenuItem {
                action: DiffMenuAction::Align,
                enabled: fresh && self.notice.is_none(),
                checked: self.modes.aligned,
            },
            DiffMenuItem {
                action: DiffMenuAction::Sync,
                enabled: !self.modes.aligned,
                checked: self.modes.sync || self.modes.aligned,
            },
        ];
        let owner = window
            .window_handle()
            .downcast::<Self>()
            .expect("the comparison window");
        let parent = native_handle(window);
        let display = window
            .display(cx)
            .map_or_else(|| window.bounds(), |display| display.bounds());
        let mut origin = window.bounds().origin + position;
        origin.x = origin
            .x
            .max(display.left())
            .min((display.right() - px(279.)).max(display.left()));
        origin.y = origin
            .y
            .max(display.top())
            .min((display.bottom() - px(174.)).max(display.top()));
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    origin,
                    size(px(279.), px(174.)),
                ))),
                titlebar: None,
                kind: WindowKind::PopUp,
                is_minimizable: false,
                is_movable: false,
                is_resizable: false,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    DiffMenu::new(
                        owner,
                        parent,
                        side,
                        entries,
                        1 - target.unwrap_or(1),
                        window,
                        cx,
                    )
                })
            },
        ) {
            Ok(menu) => self.menu = Some(menu),
            Err(error) => {
                self.error = Some(format!("Cannot open the comparison menu: {error}"));
                cx.notify();
            }
        }
    }
    fn context_action(
        &mut self,
        side: usize,
        action: DiffMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_side = side;
        match action {
            DiffMenuAction::Accept => self.apply_selected_from(side, false, cx),
            DiffMenuAction::Append => self.apply_selected_from(side, true, cx),
            DiffMenuAction::Clipboard => self.open_clipboard(side, window, cx),
            DiffMenuAction::Collapse => {
                if !self.layout_current(cx) {
                    return;
                }
                self.modes.collapsed = !self.settings.read(cx).modes(self.place()).collapsed;
                self.store_mode(
                    SettingsChange::Collapse(self.place(), self.modes.collapsed),
                    cx,
                );
                if self.modes.collapsed {
                    self.folding.collapse_all();
                    let row = if side == 0 {
                        self.disk
                            .as_ref()
                            .map_or(0, |editor| editor.read(cx).caret_row())
                    } else {
                        self.memory.read(cx).caret_row()
                    };
                    self.folding.reveal(side, row);
                } else {
                    self.folding.expand_all();
                }
                self.project(cx);
                rustgit_client::diagnostic!(
                    "EDITOR_DIFF_COLLAPSE enabled={}",
                    self.modes.collapsed
                );
                cx.notify();
            }
            DiffMenuAction::Align => {
                if !self.layout_current(cx) {
                    return;
                }
                self.modes.aligned = !self.modes.aligned;
                self.store_mode(SettingsChange::Align(self.modes.aligned), cx);
                self.project(cx);
                rustgit_client::diagnostic!(
                    "EDITOR_DIFF_MODE aligned={} sync={}",
                    self.modes.aligned,
                    self.modes.sync
                );
                cx.notify();
            }
            DiffMenuAction::Sync => {
                if self.modes.aligned {
                    return;
                }
                self.modes.sync = !self.modes.sync;
                self.store_mode(SettingsChange::Sync(self.place(), self.modes.sync), cx);
                rustgit_client::diagnostic!(
                    "EDITOR_DIFF_MODE aligned={} sync={}",
                    self.modes.aligned,
                    self.modes.sync
                );
                cx.notify();
            }
        }
        let _ = window;
    }

    fn transfer_target(&self, side: usize, cx: &App) -> Option<usize> {
        let disk = self.disk.as_ref()?;
        match (
            disk.read(cx).is_read_only(),
            self.memory.read(cx).is_read_only(),
        ) {
            (true, true) => None,
            (true, false) => Some(1),
            (false, true) => Some(0),
            (false, false) => Some(1 - side),
        }
    }
    fn restore_actions(&self, cx: &mut App) {
        if let Some(disk) = &self.disk {
            let left = !self.memory.read(cx).is_read_only();
            let right = !disk.read(cx).is_read_only();
            disk.update(cx, |editor, cx| editor.set_diff_actions(left, cx));
            self.memory
                .update(cx, |editor, cx| editor.set_diff_actions(right, cx));
        }
    }
    fn apply_difference_from(
        &mut self,
        side: usize,
        index: usize,
        append: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.layout_current(cx) {
            return;
        }
        let (Some(block), Some(disk)) = (self.blocks.get(index), &self.disk) else {
            return;
        };
        if append && block.kind() != rustgit_client::diff::RowKind::Changed {
            return;
        }
        let (source, target, oriented) = if side == 0 {
            (disk.clone(), self.memory.clone(), block.clone())
        } else {
            (
                self.memory.clone(),
                disk.clone(),
                rustgit_client::diff_scroll::Block {
                    start: [block.start[1], block.start[0]],
                    end: [block.end[1], block.end[0]],
                },
            )
        };
        if target.read(cx).is_read_only() {
            return;
        }
        let Some(edit) = target
            .read(cx)
            .diff_edit(source.read(cx), &oriented, append)
        else {
            return;
        };
        self.disable_actions(cx);
        let capture_editor = target.read(cx).focus.is_focused(window);
        let applied = target.update(cx, |editor, cx| {
            editor.apply_diff_edit(edit, capture_editor, cx)
        });
        rustgit_client::diagnostic!(
            "EDITOR_CONFLICT apply index={} append={} success={} revision={}",
            index,
            append,
            applied,
            self.memory.read(cx).revision()
        );
        if self.clipboard.is_some() {
            rustgit_client::diagnostic!(
                "EDITOR_CLIPBOARD apply source={} target={} index={} append={} success={}",
                side,
                1 - side,
                index,
                append,
                applied
            );
        }
        if !applied {
            self.restore_actions(cx);
        }
    }
    fn apply_selected(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.apply_shortcut(0, window, cx);
    }
    fn apply_shortcut(&mut self, source_side: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(disk) = &self.disk else {
            return;
        };
        let side = if disk.read(cx).focus.is_focused(window) {
            0
        } else if self.memory.read(cx).focus.is_focused(window) {
            1
        } else {
            return;
        };
        if self.transfer_target(side, cx) == Some(1 - source_side) {
            self.apply_selected_from(side, false, cx);
        }
    }
    fn apply_selected_from(&mut self, side: usize, append: bool, cx: &mut Context<Self>) {
        if !self.layout_current(cx) {
            return;
        }
        let Some(target_side) = self.transfer_target(side, cx) else {
            return;
        };
        let Some(disk) = &self.disk else {
            return;
        };
        let editors = [disk.clone(), self.memory.clone()];
        let lines = editors[side].read(cx).selected_diff_lines();
        let source_side = 1 - target_side;
        let edits: Vec<_> = self
            .blocks
            .iter()
            .filter(|block| block.selected(side, &lines))
            .filter(|block| !append || block.start[source_side] != block.end[source_side])
            .filter_map(|block| {
                let oriented = if target_side == 1 {
                    block.clone()
                } else {
                    rustgit_client::diff_scroll::Block {
                        start: [block.start[1], block.start[0]],
                        end: [block.end[1], block.end[0]],
                    }
                };
                editors[target_side].read(cx).diff_edit(
                    editors[source_side].read(cx),
                    &oriented,
                    append,
                )
            })
            .collect();
        let count = edits.len();
        if count == 0 {
            return;
        }
        self.disable_actions(cx);
        let applied = editors[target_side].update(cx, |editor, cx| {
            editor.apply_diff_edits(edits, side == target_side, cx)
        });
        rustgit_client::diagnostic!(
            "EDITOR_CONFLICT apply_selection side={} selected={} success={} revision={}",
            side,
            count,
            applied,
            self.memory.read(cx).revision()
        );
        if self.clipboard.is_some() {
            rustgit_client::diagnostic!(
                "EDITOR_CLIPBOARD apply_selection source={} target={} selected={} append={} success={}",
                source_side,
                target_side,
                count,
                append,
                applied
            );
        }
        if !applied {
            self.restore_actions(cx);
        }
    }

    fn sync_scroll(&mut self, side: usize, event: &crate::input::Scrolled, cx: &mut Context<Self>) {
        self.last_side = side;
        if !self.modes.sync && !self.modes.aligned {
            return;
        }
        let Some(disk) = &self.disk else {
            return;
        };
        let peer = if side == 0 {
            self.memory.clone()
        } else {
            disk.clone()
        };
        let mut offset = peer.read(cx).scroll_offset();
        if event.offset.x != event.previous.x {
            offset.x = event.offset.x;
        }
        if self.modes.aligned
            && disk.read(cx).has_projection()
            && self.memory.read(cx).has_projection()
            && event.offset.y != event.previous.y
        {
            offset.y = event.offset.y;
        } else if !event.empty
            && event.offset.y != event.previous.y
            && (disk.read(cx).has_folding() || self.memory.read(cx).has_folding())
        {
            let master = if side == 0 { disk } else { &self.memory };
            let height = f32::from(event.line_height);
            let phase = f32::from(event.height) / 3.;
            let anchor = f32::from(-event.offset.y) + phase;
            let logical = master
                .read(cx)
                .logical_row_at_visual((anchor / height).floor() as usize);
            let transferred = self.scroll_map.transfer(side, logical);
            let visual = peer.read(cx).projected_row(transferred);
            offset.y = -px((visual as f32 * height + anchor % height - phase).max(0.));
        } else if !event.empty
            && event.offset.y != event.previous.y
            && let Some(y) = self.scroll_map.vertical_offset(
                side,
                f32::from(-event.offset.y),
                f32::from(event.height),
                f32::from(event.line_height),
                f32::from(-offset.y),
            )
        {
            offset.y = -px(y);
        }
        peer.update(cx, |editor, cx| editor.sync_scroll(offset, cx));
    }

    fn current_side(&self, window: &Window, cx: &App) -> usize {
        if self
            .disk
            .as_ref()
            .is_some_and(|editor| editor.read(cx).focus.is_focused(window))
        {
            0
        } else if self.memory.read(cx).focus.is_focused(window) {
            1
        } else {
            self.last_side
        }
    }
    fn navigation_target(&self, side: usize, forward: bool, cx: &App) -> Option<usize> {
        if !self.layout_current(cx) {
            return None;
        }
        let editor = if side == 0 {
            self.disk.as_ref().unwrap_or(&self.memory)
        } else {
            &self.memory
        };
        let editor = editor.read(cx);
        rustgit_client::diff_scroll::navigation_target(
            &self.blocks,
            side,
            editor.caret_row(),
            editor.line_count(),
            forward,
        )
    }
    fn navigate(&mut self, delta: isize, window: &Window, cx: &mut Context<Self>) {
        let side = self.current_side(window, cx);
        let Some(index) = self.navigation_target(side, delta > 0, cx) else {
            return;
        };
        self.last_side = side;
        let [left, right] = self.blocks[index].start;
        // Rebased moves both carets before it positions the two viewports.
        // The final suppressed offsets below prevent a reverse sync event.
        if let Some(disk) = &self.disk {
            disk.update(cx, |editor, cx| editor.caret_to_row(left, cx));
        }
        self.memory
            .update(cx, |editor, cx| editor.caret_to_row(right, cx));
        rustgit_client::diagnostic!(
            "EDITOR_DIFF_NAVIGATE side={} index={} left={} right={}",
            side,
            index,
            left,
            right
        );
        if let Some(disk) = &self.disk {
            if self.modes.aligned
                && disk.read(cx).has_projection()
                && self.memory.read(cx).has_projection()
            {
                let (master, peer, row) = if self.last_side == 0 {
                    (disk, &self.memory, left)
                } else {
                    (&self.memory, disk, right)
                };
                master.update(cx, |editor, cx| editor.scroll_to_row(row, cx));
                let offset = master.read(cx).scroll_offset();
                peer.update(cx, |editor, cx| editor.sync_scroll(offset, cx));
                return;
            }
            disk.update(cx, |editor, cx| editor.scroll_to_row(left, cx));
        }
        self.memory
            .update(cx, |editor, cx| editor.scroll_to_row(right, cx));
        cx.notify();
    }
    fn accept(&mut self, window: &mut Window) {
        if self.child.is_some() {
            return;
        }
        if self.clipboard.is_some() {
            window.remove_window();
            return;
        }
        if self.controls[1].is_focused(window) {
            window.remove_window();
        } else if self.disk.is_some() {
            self.keep = true;
            window.remove_window();
        }
    }
    fn traverse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard.is_some() {
            window.focus(&self.controls[0]);
            return;
        }
        window.focus(if self.controls[1].is_focused(window) {
            &self.controls[0]
        } else {
            &self.controls[1]
        });
        cx.notify();
    }
}

impl Render for ConflictDiff {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.disk.is_some();
        let side = self.current_side(window, cx);
        let navigation = [
            self.navigation_target(side, false, cx).is_some(),
            self.navigation_target(side, true, cx).is_some(),
        ];
        if self.navigation != Some(navigation) {
            self.navigation = Some(navigation);
            rustgit_client::diagnostic!(
                "EDITOR_DIFF_NAVIGATION hwnd={} previous={} next={}",
                native_handle(window),
                navigation[0],
                navigation[1]
            );
        }
        let mut footer = div().flex().justify_end().gap(px(12.)).child(
            button(if self.clipboard.is_some() {
                "Close"
            } else {
                "Save Memory Content"
            })
            .track_focus(&self.controls[0])
            .bg(rgb(0x3574f0))
            .text_color(rgb(0xffffff))
            .opacity(if ready { 1. } else { 0.5 })
            .on_click(cx.listener(|this, event, window, _| {
                if matches!(event, ClickEvent::Mouse(_)) {
                    window.focus(&this.controls[0]);
                    this.accept(window);
                }
            })),
        );
        if self.clipboard.is_none() {
            footer = footer.child(button("Cancel").track_focus(&self.controls[1]).on_click(
                cx.listener(|this, event, window, _| {
                    if matches!(event, ClickEvent::Mouse(_)) && this.child.is_none() {
                        window.remove_window();
                    }
                }),
            ));
        }

        div()
            .size_full()
            .relative()
            .bg(rgb(0x191a1c))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .flex()
            .flex_col()
            .pt(px(50.))
            .px(px(18.))
            .pb(px(12.))
            .gap(px(10.))
            .track_focus(&self.focus)
            .key_context("FileConflict FileConflictDiff")
            .child(crate::modal::drag_region())
            .child(titlebar(self.title.clone()))
            .child(div().absolute().right(px(8.)).top(px(8.)).child(
                tool("close", "Close").on_click(cx.listener(|this, event, window, _| {
                    if matches!(event, ClickEvent::Mouse(_)) && this.child.is_none() {
                        window.remove_window();
                    }
                })),
            ))
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .bg(rgb(0x212326))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        tool_enabled("up", "Previous Difference", navigation[0]).on_click(
                            cx.listener(|this, event, window, cx| {
                                if matches!(event, ClickEvent::Mouse(_)) {
                                    this.navigate(-1, window, cx);
                                }
                            }),
                        ),
                    )
                    .child(
                        tool_enabled("down", "Next Difference", navigation[1]).on_click(
                            cx.listener(|this, event, window, cx| {
                                if matches!(event, ClickEvent::Mouse(_)) {
                                    this.navigate(1, window, cx);
                                }
                            }),
                        ),
                    )
                    .child(tool("refresh", "Refresh Comparison").on_click(cx.listener(
                        |this, event, _, cx| {
                            if matches!(event, ClickEvent::Mouse(_)) {
                                this.debounce.take();
                                this.cancel_current(cx);
                                this.pending = true;
                                this.submit(cx);
                            }
                        },
                    )))
                    .child(div().flex_1())
                    .child(if self.busy_visible {
                        "Calculating…".into()
                    } else {
                        format!(
                            "{} {}",
                            self.blocks.len(),
                            if self.blocks.len() == 1 {
                                "difference"
                            } else {
                                "differences"
                            }
                        )
                    }),
            )
            .when_some(
                ready
                    .then(|| {
                        self.error
                            .clone()
                            .or_else(|| self.settings.read(cx).error.clone())
                            .or_else(|| self.notice.clone())
                    })
                    .flatten(),
                |view, error| {
                    view.child(
                        div()
                            .text_color(rgb(0xf2a6a6))
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(error),
                    )
                },
            )
            .child(if let Some(disk) = &self.disk {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .w_full()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(if self.clipboard.is_some() {
                                        "From clipboard"
                                    } else {
                                        "File system content"
                                    }),
                            )
                            .child(div().flex_1().min_h_0().child(disk.clone())),
                    )
                    .child(comparison_divider(
                        disk.clone(),
                        self.memory.clone(),
                        self.blocks.clone(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .w_full()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(self.clipboard.as_ref().map_or_else(
                                        || "Memory content".to_string(),
                                        |clip| clip.right_title.clone(),
                                    )),
                            )
                            .child(div().flex_1().min_h_0().child(self.memory.clone())),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.error.clone().unwrap_or_else(|| "Loading…".into()))
                    .into_any_element()
            })
            .child(footer)
            .on_action(cx.listener(|this, _: &Accept, window, _| this.accept(window)))
            .on_action(cx.listener(|this, _: &PrimaryAccept, window, _| {
                window.focus(&this.controls[0]);
                this.accept(window);
            }))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, window, cx| this.traverse(window, cx)))
            .on_action(cx.listener(|this, _: &Previous, window, cx| this.traverse(window, cx)))
            .on_action(
                cx.listener(|this, _: &NextDifference, window, cx| this.navigate(1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousDifference, window, cx| {
                    this.navigate(-1, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ApplyDiskSelection, window, cx| {
                this.apply_selected(window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &IgnoreReadonlyApply, window, cx| {
                this.apply_shortcut(1, window, cx);
                cx.stop_propagation();
            }))
    }
}

#[derive(Clone, Copy, Debug)]
enum DiffMenuAction {
    Accept,
    Append,
    Clipboard,
    Collapse,
    Align,
    Sync,
}
impl DiffMenuAction {
    fn label(self) -> &'static str {
        match self {
            Self::Accept => "Accept",
            Self::Append => "Append",
            Self::Clipboard => "Compare with Clipboard",
            Self::Collapse => "Collapse Unchanged Fragments",
            Self::Align => "Align Changes In Side-by-Side Diff",
            Self::Sync => "Synchronize Scrolling",
        }
    }
}
struct DiffMenuItem {
    action: DiffMenuAction,
    enabled: bool,
    checked: bool,
}
struct DiffMenu {
    ownership: Option<Ownership>,
    owner: WindowHandle<ConflictDiff>,
    side: usize,
    entries: Vec<DiffMenuItem>,
    cursor: Option<usize>,
    pointer: Option<Point<Pixels>>,
    focus: FocusHandle,
    chosen: Option<DiffMenuAction>,
    closing: bool,
    restore: bool,
    accept_source: usize,
}
impl DiffMenu {
    fn new(
        owner: WindowHandle<ConflictDiff>,
        parent: isize,
        side: usize,
        entries: Vec<DiffMenuItem>,
        accept_source: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_window_title("Diff Context");
        let focus = cx.focus_handle();
        window.focus(&focus);
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() && !this.closing {
                this.restore = false;
                this.close(window);
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner;
            let side = this.side;
            let restore = this.restore;
            let chosen = this.chosen.take();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |viewer, window, cx| {
                    viewer.menu = None;
                    if let Some(action) = chosen {
                        viewer.context_action(side, action, window, cx);
                    }
                    if restore && viewer.child.is_none() {
                        window.activate_window();
                        let editor = if side == 0 {
                            viewer.disk.as_ref()
                        } else {
                            Some(&viewer.memory)
                        };
                        if let Some(editor) = editor {
                            window.focus(&editor.read(cx).focus);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        for (index, item) in entries.iter().enumerate() {
            rustgit_client::diagnostic!(
                "EDITOR_DIFF_MENU row={} label={:?} enabled={} checked={}",
                index,
                item.action.label(),
                item.enabled,
                item.checked
            );
        }
        Self {
            ownership: Some(Ownership::popup(window, parent)),
            owner,
            side,
            entries,
            cursor: None,
            pointer: None,
            focus,
            chosen: None,
            closing: false,
            restore: true,
            accept_source,
        }
    }
    fn close(&mut self, window: &mut Window) {
        if !self.closing {
            self.closing = true;
            window.remove_window();
        }
    }
    fn choose(&mut self, index: usize, window: &mut Window) {
        if let Some(item) = self.entries.get(index)
            && item.enabled
        {
            self.chosen = Some(item.action);
            self.close(window);
        }
    }
    fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.entries.len();
        let start = self.cursor.unwrap_or(if delta > 0 { count - 1 } else { 0 });
        for step in 1..=count {
            let index =
                (start as isize + delta * step as isize).rem_euclid(count as isize) as usize;
            if self.entries[index].enabled {
                self.cursor = Some(index);
                cx.notify();
                break;
            }
        }
    }
}
impl Render for DiffMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(CHROME))
            .text_color(rgb(0xced0d6))
            .font_family("Inter")
            .text_size(px(13.))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(7.))
            .overflow_hidden()
            .py(px(5.))
            .key_context("DiffMenu")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_cursor(1, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.move_cursor(-1, cx)))
            .on_action(cx.listener(|this, _: &MenuFirst, _, cx| {
                this.cursor = None;
                this.move_cursor(1, cx);
            }))
            .on_action(cx.listener(|this, _: &MenuLast, _, cx| {
                this.cursor = None;
                this.move_cursor(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &Accept, window, _| {
                if let Some(index) = this.cursor {
                    this.choose(index, window);
                }
            }))
            .on_action(cx.listener(|this, _: &ApplyDiskSelection, window, _| {
                if this.accept_source == 0 {
                    this.choose(0, window);
                }
            }))
            .on_action(cx.listener(|this, _: &IgnoreReadonlyApply, window, _| {
                if this.accept_source == 1 {
                    this.choose(0, window);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, _| this.close(window)))
            .children(self.entries.iter().enumerate().map(|(index, item)| {
                div()
                    .flex()
                    .flex_col()
                    .when(index == 2 || index == 3, |view| {
                        view.child(div().h(px(1.)).my(px(4.)).mx(px(5.)).bg(rgb(0x393b40)))
                    })
                    .child(
                        div()
                            .id(index)
                            .h(px(24.))
                            .px(px(6.))
                            .mx(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(4.))
                            .when(self.cursor == Some(index) && item.enabled, |view| {
                                view.bg(rgb(SELECTED))
                            })
                            .when(!item.enabled, |view| view.opacity(0.4))
                            .child(
                                div()
                                    .w(px(16.))
                                    .flex_shrink_0()
                                    .when(item.checked, |view| view.child(icon("check")))
                                    .when(matches!(item.action, DiffMenuAction::Accept), |view| {
                                        view.child(icon(if self.accept_source == 0 {
                                            "diff-accept"
                                        } else {
                                            "diff-accept-right"
                                        }))
                                    })
                                    .when(matches!(item.action, DiffMenuAction::Append), |view| {
                                        view.child(icon(if self.accept_source == 0 {
                                            "diff-append"
                                        } else {
                                            "diff-append-right"
                                        }))
                                    }),
                            )
                            .child(item.action.label())
                            .child(div().flex_1())
                            .when(matches!(item.action, DiffMenuAction::Accept), |view| {
                                view.child(div().text_color(rgb(MUTED)).child(
                                    if self.accept_source == 0 {
                                        "Ctrl+Alt+R"
                                    } else {
                                        "Ctrl+Alt+A"
                                    },
                                ))
                            })
                            .on_mouse_move(cx.listener(
                                move |this, event: &MouseMoveEvent, _, cx| {
                                    if this.pointer != Some(event.position) {
                                        this.pointer = Some(event.position);
                                        if this.entries[index].enabled {
                                            this.cursor = Some(index);
                                            cx.notify();
                                        }
                                    }
                                },
                            ))
                            .on_click(cx.listener(move |this, event, window, _| {
                                if matches!(event, ClickEvent::Mouse(_)) {
                                    this.choose(index, window);
                                }
                            })),
                    )
            }))
    }
}
