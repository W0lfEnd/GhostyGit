use super::*;
use crate::{
    input::Submitted,
    modal::{Ownership, native_handle},
};
use rustgit_client::shelf::Shelf;

actions!(
    saved_dialog,
    [
        Accept,
        Cancel,
        Next,
        Previous,
        Activate,
        ToggleIndex,
        ToggleUntracked
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("SavedDialog")),
        KeyBinding::new("ctrl-enter", Accept, Some("SavedDialog")),
        KeyBinding::new("escape", Cancel, Some("SavedDialog")),
        KeyBinding::new("tab", Next, Some("SavedDialog")),
        KeyBinding::new("shift-tab", Previous, Some("SavedDialog")),
        KeyBinding::new("space", Activate, Some("SavedDialog")),
        KeyBinding::new("alt-i", ToggleIndex, Some("SavedDialog")),
        KeyBinding::new("alt-u", ToggleUntracked, Some("SavedDialog")),
    ]);
}

pub(super) enum Mode {
    Rename(Shelf),
    Delete(Shelf),
    RemoveStashes(rustgit_client::stash::Removal),
    CreateStash { root: PathBuf, branch: String },
}
impl Mode {
    fn title(&self) -> String {
        match self {
            Self::Rename(_) => "Rename Shelved Changelist".into(),
            Self::Delete(_) => "Delete from Shelf".into(),
            Self::CreateStash { .. } => "Stash".into(),
            Self::RemoveStashes(removal) => removal.selected().map_or_else(
                || "Remove All Stashes?".into(),
                |entry| format!("Remove Stash {}?", entry.selector),
            ),
        }
    }
    fn button(&self) -> &'static str {
        match self {
            Self::Rename(_) => "Rename",
            Self::Delete(_) => "Delete",
            Self::CreateStash { .. } => "Create Stash",
            Self::RemoveStashes(_) => "Yes",
        }
    }
    fn cancel(&self) -> &'static str {
        if matches!(self, Self::RemoveStashes(_)) {
            "No"
        } else {
            "Cancel"
        }
    }
}

pub(super) struct SavedDialog {
    ownership: Option<Ownership>,
    owner: WindowHandle<Client>,
    mode: Mode,
    name: Entity<Editor>,
    focus: FocusHandle,
    controls: [FocusHandle; 4],
    keep_index: bool,
    include_untracked: bool,
    request: Option<Request>,
    error: Option<String>,
}

impl Client {
    pub(super) fn open_create_stash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = &self.repo else {
            return;
        };
        self.popup = None;
        self.open_saved_dialog(
            Mode::CreateStash {
                root: repo.root.clone(),
                branch: self.snapshot.branch.clone(),
            },
            window,
            cx,
        );
    }

    pub(super) fn open_saved_dialog(
        &mut self,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saved_dialog.is_some() || self.busy {
            return;
        }
        let owner = window
            .window_handle()
            .downcast::<Client>()
            .expect("the main client window");
        let parent = native_handle(window);
        let dimensions = if matches!(mode, Mode::CreateStash { .. }) {
            size(px(600.), px(350.))
        } else {
            size(px(540.), px(220.))
        };
        let bounds = Bounds::new(
            window.bounds().center() - point(dimensions.width / 2., dimensions.height / 2.),
            dimensions,
        );
        let title = mode.title();
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.clone().into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_minimizable: false,
                is_resizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| SavedDialog::new(owner, mode, parent, window, cx)),
        ) {
            Ok(dialog) => self.saved_dialog = Some(dialog),
            Err(error) => self.report_push_error(format!("Cannot open {title}: {error}"), cx),
        }
    }
}

impl SavedDialog {
    fn new(
        owner: WindowHandle<Client>,
        mode: Mode,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| Editor::new("", matches!(mode, Mode::CreateStash { .. }), cx));
        let controls = std::array::from_fn(|_| cx.focus_handle());
        if let Mode::Rename(shelf) = &mode {
            name.update(cx, |editor, cx| {
                editor.set_text(shelf.message.clone(), true, cx)
            });
            window.focus(&name.read(cx).focus);
        } else if matches!(mode, Mode::CreateStash { .. }) {
            window.focus(&name.read(cx).focus);
        } else {
            window.focus(&controls[2]);
        }
        cx.observe(&name, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&name, window, |this, _, _: &Submitted, window, cx| {
            this.accept(window, cx)
        })
        .detach();
        for handle in &controls {
            cx.on_focus_in(handle, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(handle, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner;
            let request = this.request.take();
            let creating = matches!(this.mode, Mode::CreateStash { .. });
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, window, cx| {
                    client.saved_dialog = None;
                    window.activate_window();
                    window.focus(if creating && !client.stash_tab && !client.shelf_tab {
                        &client.changes_focus
                    } else {
                        &client.stash_focus
                    });
                    if let Some(request) = request {
                        client.request(request, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            mode,
            name,
            focus: cx.focus_handle(),
            controls,
            keep_index: false,
            include_untracked: false,
            request: None,
            error: None,
        }
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls[3].is_focused(window) {
            window.remove_window();
            return;
        }
        self.request = Some(match &self.mode {
            Mode::Rename(shelf) => {
                let name = self.name.read(cx).text_owned();
                if name.trim().is_empty() || name.len() > 64 * 1024 || name.contains('\0') {
                    self.error = Some("Enter a shelf name within 64 KiB.".into());
                    cx.notify();
                    return;
                }
                Request::RenameShelf(shelf.clone(), name)
            }
            Mode::Delete(shelf) => Request::DeleteShelf(shelf.clone()),
            Mode::RemoveStashes(removal) => Request::RemoveStashes(removal.clone()),
            Mode::CreateStash { branch, .. } => Request::CreateStash(
                rustgit_client::stash::CreateOptions {
                    message: self.name.read(cx).text_owned(),
                    keep_index: self.keep_index,
                    include_untracked: self.include_untracked,
                },
                branch.clone(),
            ),
        });
        window.remove_window();
    }

    fn traverse(&self, delta: isize, window: &mut Window, cx: &Context<Self>) {
        let mut handles = Vec::new();
        if matches!(self.mode, Mode::Rename(_) | Mode::CreateStash { .. }) {
            handles.push(self.name.read(cx).focus.clone());
        }
        if matches!(self.mode, Mode::CreateStash { .. }) {
            handles.extend_from_slice(&self.controls[..2]);
        }
        handles.extend_from_slice(&self.controls[2..]);
        let index = handles
            .iter()
            .position(|handle| handle.is_focused(window))
            .unwrap_or(0);
        let next = (index as isize + delta).rem_euclid(handles.len() as isize) as usize;
        window.focus(&handles[next]);
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!("SAVED_DIALOG focus={next}");
        }
    }
}

impl Render for SavedDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("saved-dialog")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .p(px(20.))
            .gap(px(if matches!(self.mode, Mode::CreateStash { .. }) {
                10.
            } else {
                16.
            }))
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(20.))
            .child(crate::modal::drag_region())
            .track_focus(&self.focus)
            .key_context("SavedDialog")
            .on_action(cx.listener(|this, _: &Accept, window, cx| this.accept(window, cx)))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .capture_action(cx.listener(|this, _: &Next, window, cx| {
                this.traverse(1, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Previous, window, cx| {
                this.traverse(-1, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Activate, window, cx| {
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!(
                        "SAVED_ACTIVATE keep_focus={} untracked_focus={} keep={} untracked={}",
                        this.controls[0].is_focused(window),
                        this.controls[1].is_focused(window),
                        this.keep_index,
                        this.include_untracked
                    );
                }
                if matches!(this.mode, Mode::CreateStash { .. })
                    && this.controls[0].is_focused(window)
                {
                    this.keep_index = !this.keep_index;
                    cx.stop_propagation();
                    cx.notify();
                } else if matches!(this.mode, Mode::CreateStash { .. })
                    && this.controls[1].is_focused(window)
                {
                    this.include_untracked = !this.include_untracked;
                    cx.stop_propagation();
                    cx.notify();
                } else if this.controls[2].is_focused(window) || this.controls[3].is_focused(window)
                {
                    this.accept(window, cx);
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleIndex, window, cx| {
                if matches!(this.mode, Mode::CreateStash { .. }) {
                    this.keep_index = !this.keep_index;
                    window.focus(&this.controls[0]);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleUntracked, window, cx| {
                if matches!(this.mode, Mode::CreateStash { .. }) {
                    this.include_untracked = !this.include_untracked;
                    window.focus(&this.controls[1]);
                    cx.notify();
                }
            }))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(14.))
                    .child(self.mode.title()),
            )
            .child(match &self.mode {
                Mode::Rename(_) => div()
                    .h(px(30.))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded(px(4.))
                    .px(px(6.))
                    .py(px(4.))
                    .child(self.name.clone())
                    .into_any_element(),
                Mode::Delete(shelf) => div()
                    .child(format!("Delete '{}' from the shelf?", shelf.message))
                    .into_any_element(),
                Mode::RemoveStashes(removal) => div()
                    .flex()
                    .gap(px(14.))
                    .child(
                        img(ImageSource::Resource(Resource::Embedded(
                            if removal.selected().is_some() {
                                "question-dialog"
                            } else {
                                "warning-dialog"
                            }
                            .into(),
                        )))
                        .size(px(28.)),
                    )
                    .child(div().flex_1().min_w_0().whitespace_normal().child(
                        removal.selected().map_or_else(
                            || "Remove all stashes? This cannot be undone.".into(),
                            |entry| {
                                format!(
                                    "Do you want to remove {}?\n\"{}\"",
                                    entry.selector, entry.message
                                )
                            },
                        ),
                    ))
                    .into_any_element(),
                Mode::CreateStash { root, branch } => div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .child(div().w(px(110.)).child("Git root:"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(root.to_string_lossy().into_owned()),
                            ),
                    )
                    .child(
                        div()
                            .h(px(20.))
                            .flex()
                            .child(div().w(px(110.)).child("Current branch:"))
                            .child(branch.clone()),
                    )
                    .child("Message:")
                    .child(
                        div()
                            .h(px(64.))
                            .p(px(6.))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .rounded(px(4.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.name.update(cx, |editor, cx| {
                                        window.focus(&editor.focus);
                                        cx.notify();
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(22.))
                            .child(
                                div()
                                    .id("stash-keep-index")
                                    .track_focus(&self.controls[0])
                                    .flex()
                                    .gap(px(7.))
                                    .child(checkbox(self.keep_index))
                                    .child("Keep index")
                                    .on_click(cx.listener(|this, event, window, cx| {
                                        if !matches!(event, ClickEvent::Mouse(_)) {
                                            return;
                                        }
                                        window.focus(&this.controls[0]);
                                        this.keep_index = !this.keep_index;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("stash-include-untracked")
                                    .track_focus(&self.controls[1])
                                    .flex()
                                    .gap(px(7.))
                                    .child(checkbox(self.include_untracked))
                                    .child("Include untracked")
                                    .on_click(cx.listener(|this, event, window, cx| {
                                        if !matches!(event, ClickEvent::Mouse(_)) {
                                            return;
                                        }
                                        window.focus(&this.controls[1]);
                                        this.include_untracked = !this.include_untracked;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element(),
            })
            .when_some(self.error.clone(), |view, error| {
                view.child(div().text_color(rgb(0xf2a6a6)).child(error))
            })
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button(self.mode.button())
                            .track_focus(&self.controls[2])
                            .on_click(cx.listener(|this, event, window, cx| {
                                if !matches!(event, ClickEvent::Mouse(_)) {
                                    return;
                                }
                                window.focus(&this.controls[2]);
                                this.accept(window, cx);
                            })),
                    )
                    .child(
                        button(self.mode.cancel())
                            .track_focus(&self.controls[3])
                            .on_click(cx.listener(|_, event, window, _| {
                                if matches!(event, ClickEvent::Mouse(_)) {
                                    window.remove_window();
                                }
                            })),
                    ),
            )
    }
}
