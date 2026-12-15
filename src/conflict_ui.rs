use super::*;
use crate::modal::{Ownership, native_handle};
use rustgit_client::conflict::{Conflict, MergeFile, Side};
use std::hash::{Hash, Hasher};

actions!(
    conflicts,
    [
        Close,
        Merge,
        Yours,
        Theirs,
        Next,
        Previous,
        Apply,
        Confirm,
        CancelPrompt
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some("Conflicts")),
        KeyBinding::new("enter", Merge, Some("Conflicts")),
        KeyBinding::new("down", Next, Some("Conflicts")),
        KeyBinding::new("up", Previous, Some("Conflicts")),
        KeyBinding::new("alt-y", Yours, Some("Conflicts")),
        KeyBinding::new("alt-t", Theirs, Some("Conflicts")),
        KeyBinding::new("escape", Close, Some("MergeFile")),
        KeyBinding::new("ctrl-enter", Apply, Some("MergeFile")),
        KeyBinding::new("enter", Confirm, Some("MergePrompt")),
        KeyBinding::new("escape", CancelPrompt, Some("MergePrompt")),
    ]);
}

impl Client {
    pub(super) fn open_conflicts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.conflict_window.is_some() {
            return;
        }
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let parent = native_handle(window);
        let owner = cx.weak_entity();
        let merge_resume = self.branch_merge_resume.clone();
        let bounds = Bounds::new(
            window.bounds().center() - point(px(390.), px(220.)),
            size(px(780.), px(440.)),
        );
        match cx.open_window(
            dialog_options("Conflicts".into(), bounds, size(px(600.), px(340.))),
            |window, cx| {
                cx.new(|cx| ConflictDialog::new(owner, repo, parent, merge_resume, window, cx))
            },
        ) {
            Ok(dialog) => self.conflict_window = Some(dialog),
            Err(error) => self.report_push_error(format!("Cannot open Conflicts: {error}"), cx),
        }
    }
}

fn dialog_options(
    title: SharedString,
    bounds: Bounds<Pixels>,
    minimum: Size<Pixels>,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            appears_transparent: true,
            ..Default::default()
        }),
        window_min_size: Some(minimum),
        is_minimizable: false,
        ..Default::default()
    }
}

pub(super) struct ConflictDialog {
    ownership: Option<Ownership>,
    owner: WeakEntity<Client>,
    repo: Repository,
    worker: Worker,
    epoch: u64,
    focus: FocusHandle,
    files: Vec<Conflict>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    busy: bool,
    status: String,
    error: bool,
    editor: Option<WindowHandle<MergeEditor>>,
    merge_resume: Option<rustgit_client::branch_merge::Continuation>,
}

impl ConflictDialog {
    fn new(
        owner: WeakEntity<Client>,
        repo: Repository,
        parent: isize,
        merge_resume: Option<rustgit_client::branch_merge::Continuation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (worker, events) = Worker::new();
        let focus = cx.focus_handle();
        window.focus(&focus);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.accept(event, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, _| !this.busy && this.editor.is_none())
                .unwrap_or(true)
        });
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| {
                    client.conflict_window = None;
                    cx.notify();
                });
            });
        })
        .detach();
        let mut dialog = Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            repo,
            worker,
            epoch: 0,
            focus,
            files: Vec::new(),
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            busy: false,
            status: String::new(),
            error: false,
            editor: None,
            merge_resume,
        };
        dialog.request(Request::Conflicts, cx);
        dialog
    }

    fn request(&mut self, request: Request, cx: &mut Context<Self>) -> bool {
        let epoch = self.epoch + 1;
        let accepted = self.worker.submit(epoch, Some(self.repo.clone()), request);
        if accepted {
            self.epoch = epoch;
            self.busy = true;
            self.status = "Loading…".into();
            self.error = false;
        } else {
            self.error = true;
            self.status = "The Git worker is busy. Try again.".into();
        }
        cx.notify();
        accepted
    }

    fn accept(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if event.epoch != self.epoch {
            return;
        }
        self.busy = false;
        match event.result {
            Ok(Response::Conflicts(files)) => {
                let selected = self.files.get(self.cursor).map(|file| &file.path);
                let cursor =
                    selected.and_then(|path| files.iter().position(|file| &file.path == path));
                self.cursor = cursor
                    .unwrap_or(self.cursor)
                    .min(files.len().saturating_sub(1));
                self.files = files;
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!(
                        "CONFLICT files={:?}",
                        self.files.iter().map(|file| &file.path).collect::<Vec<_>>()
                    );
                }
                self.status = if self.files.is_empty() {
                    "All conflicts resolved".into()
                } else {
                    String::new()
                };
                if self.files.is_empty()
                    && let Some(continuation) = self.merge_resume.clone()
                {
                    self.request(Request::FinishBranchMerge(Box::new(continuation)), cx);
                }
            }
            Ok(Response::MergeFile(file)) => {
                self.status.clear();
                let title: SharedString = format!(
                    "Merge Revisions for {}",
                    self.repo
                        .root
                        .join(&file.conflict.path)
                        .to_string_lossy()
                        .replace('/', std::path::MAIN_SEPARATOR_STR)
                )
                .into();
                let bounds = Bounds::centered(None, size(px(1380.), px(780.)), cx);
                let parent = native_handle(window);
                let owner = cx.weak_entity();
                match cx.open_window(
                    dialog_options(title.clone(), bounds, size(px(960.), px(540.))),
                    |window, cx| {
                        cx.new(|cx| MergeEditor::new(owner, *file, title, parent, window, cx))
                    },
                ) {
                    Ok(editor) => self.editor = Some(editor),
                    Err(error) => {
                        self.error = true;
                        self.status = format!("Cannot open the merge editor: {error}");
                    }
                }
            }
            Ok(Response::ConflictResolved(message)) => {
                if let Some(editor) = self.editor.take() {
                    let _ = editor.update(cx, |_, window, _| window.remove_window());
                }
                let _ = self.owner.update(cx, |client, cx| {
                    client.operation_feedback = Some((message.into(), false));
                    client.request(Request::Refresh, cx);
                });
                self.request(Request::Conflicts, cx);
            }
            Ok(Response::BranchMerge(rustgit_client::branch_merge::Attempt::Complete(outcome))) => {
                let conflicts = outcome.conflicts;
                self.merge_resume = outcome.resume.clone();
                let _ = self
                    .owner
                    .update(cx, |client, cx| client.branch_merge_finished(outcome, cx));
                if conflicts {
                    self.request(Request::Conflicts, cx);
                } else {
                    window.remove_window();
                    return;
                }
            }
            Err(error) => {
                self.error = true;
                self.status = error.to_string();
                if let Some(editor) = self.editor {
                    let message = self.status.clone();
                    let _ = editor.update(cx, |editor, _, cx| {
                        editor.saving = false;
                        editor.error = Some(message);
                        cx.notify();
                    });
                }
                if event.kind == Kind::Mutation {
                    let _ = self
                        .owner
                        .update(cx, |client, cx| client.request(Request::Refresh, cx));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn resolve(&mut self, side: Option<Side>, cx: &mut Context<Self>) {
        if self.busy || self.editor.is_some() {
            return;
        }
        let Some(conflict) = self.files.get(self.cursor).cloned() else {
            return;
        };
        self.request(
            if let Some(side) = side {
                Request::AcceptConflict(Box::new(conflict), side)
            } else {
                Request::MergeFile(Box::new(conflict))
            },
            cx,
        );
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.files.is_empty() || self.busy {
            return;
        }
        self.cursor = self
            .cursor
            .saturating_add_signed(delta)
            .min(self.files.len() - 1);
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Center);
        cx.notify();
    }
}

impl Render for ConflictDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = !self.busy && !self.files.is_empty();
        div()
            .id("conflicts")
            .relative()
            .child(crate::modal::drag_region())
            .size_full()
            .flex()
            .flex_col()
            .p(px(16.))
            .gap(px(12.))
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("Conflicts")
            .on_action(cx.listener(|this, _: &Close, window, _| {
                if !this.busy && this.editor.is_none() {
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(|this, _: &Merge, _, cx| this.resolve(None, cx)))
            .on_action(cx.listener(|this, _: &Yours, _, cx| this.resolve(Some(Side::Yours), cx)))
            .on_action(cx.listener(|this, _: &Theirs, _, cx| this.resolve(Some(Side::Theirs), cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.move_selection(-1, cx)))
            .child(if self.files.len() == 1 {
                "The following file has conflicts:"
            } else {
                "The following files have conflicts:"
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .border_1()
                            .border_color(rgb(0x40434a))
                            .child(
                                div()
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .bg(rgb(0x2b2d30))
                                    .px(px(8.))
                                    .child(div().flex_1().child("Name"))
                                    .child(div().w(px(88.)).child("Yours"))
                                    .child(div().w(px(88.)).child("Theirs")),
                            )
                            .child(crate::scrollbar::list_view(
                                uniform_list(
                                    "conflict-files",
                                    self.files.len(),
                                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                        range
                                            .map(|index| {
                                                let conflict = &this.files[index];
                                                div()
                                                    .id(index)
                                                    .w_full()
                                                    .h(px(26.))
                                                    .flex()
                                                    .items_center()
                                                    .px(px(8.))
                                                    .bg(rgb(if index == this.cursor {
                                                        SELECTED
                                                    } else {
                                                        PANEL
                                                    }))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_ellipsis()
                                                            .child(
                                                                conflict
                                                                    .path
                                                                    .to_string_lossy()
                                                                    .into_owned(),
                                                            ),
                                                    )
                                                    .child(div().w(px(88.)).child(
                                                        if conflict.entry(Side::Yours).is_some() {
                                                            "Modified"
                                                        } else {
                                                            "Deleted"
                                                        },
                                                    ))
                                                    .child(div().w(px(88.)).child(
                                                        if conflict.entry(Side::Theirs).is_some() {
                                                            "Modified"
                                                        } else {
                                                            "Deleted"
                                                        },
                                                    ))
                                                    .on_click(cx.listener(
                                                        move |this, event: &ClickEvent, _, cx| {
                                                            if !this.busy {
                                                                this.cursor = index;
                                                                if event.click_count() == 2 {
                                                                    this.resolve(None, cx);
                                                                }
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                            })
                                            .collect()
                                    }),
                                )
                                .w_full()
                                .flex_1()
                                .min_h_0(),
                                &self.scroll,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .w(px(120.))
                            .child(
                                button("Accept Yours")
                                    .when(!enabled, |view| view.opacity(0.45))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.resolve(Some(Side::Yours), cx)
                                    })),
                            )
                            .child(
                                button("Accept Theirs")
                                    .when(!enabled, |view| view.opacity(0.45))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.resolve(Some(Side::Theirs), cx)
                                    })),
                            )
                            .child(
                                button("Merge…")
                                    .when(!enabled, |view| view.opacity(0.45))
                                    .on_click(cx.listener(|this, _, _, cx| this.resolve(None, cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .h(px(32.))
                    .text_color(rgb(if self.error { 0xe68787 } else { MUTED }))
                    .text_ellipsis()
                    .child(self.status.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .when(
                        self.merge_resume.is_some() && self.files.is_empty(),
                        |view| {
                            view.child(
                                button("Complete Merge")
                                    .opacity(if self.busy { 0.4 } else { 1. })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.busy
                                            && let Some(continuation) = this.merge_resume.clone()
                                        {
                                            this.request(
                                                Request::FinishBranchMerge(Box::new(continuation)),
                                                cx,
                                            );
                                        }
                                    })),
                            )
                        },
                    )
                    .child(button("Close").on_click(cx.listener(|this, _, window, _| {
                        if !this.busy && this.editor.is_none() {
                            window.remove_window();
                        }
                    }))),
            )
    }
}

#[derive(Clone, Copy)]
enum Prompt {
    Discard,
    Unprocessed,
}

struct MergeEditor {
    ownership: Option<Ownership>,
    owner: WeakEntity<ConflictDialog>,
    file: Arc<MergeFile>,
    title: SharedString,
    focus: FocusHandle,
    prompt_focus: FocusHandle,
    yours: Entity<Editor>,
    theirs: Entity<Editor>,
    base: Entity<Editor>,
    result: Entity<Editor>,
    initial_hash: u64,
    show_base: bool,
    saving: bool,
    error: Option<String>,
    prompt: Option<Prompt>,
}

impl MergeEditor {
    fn new(
        owner: WeakEntity<ConflictDialog>,
        mut file: MergeFile,
        title: SharedString,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let yours = cx.new(|cx| Editor::file(std::mem::take(&mut file.yours), true, cx));
        let theirs = cx.new(|cx| Editor::file(std::mem::take(&mut file.theirs), true, cx));
        let base = cx.new(|cx| Editor::file(std::mem::take(&mut file.base), true, cx));
        let initial_hash = text_hash(&file.result);
        let result = cx.new(|cx| Editor::file(std::mem::take(&mut file.result), false, cx));
        window.focus(&result.read(cx).focus);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| {
                this.close(window, cx);
                false
            })
            .unwrap_or(true)
        });
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |dialog, cx| {
                    dialog.editor = None;
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            file: Arc::new(file),
            title,
            focus: cx.focus_handle(),
            prompt_focus: cx.focus_handle(),
            yours,
            theirs,
            base,
            result,
            initial_hash,
            show_base: false,
            saving: false,
            error: None,
            prompt: None,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if text_hash(&self.result.read(cx).text()) == self.initial_hash {
            window.remove_window();
        } else {
            self.prompt = Some(Prompt::Discard);
            window.focus(&self.prompt_focus);
            cx.notify();
        }
    }

    fn save(&mut self, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if !confirmed
            && self.result.read(cx).text().lines().any(|line| {
                line.starts_with("<<<<<<<")
                    || line.starts_with("=======")
                    || line.starts_with(">>>>>>>")
            })
        {
            self.prompt = Some(Prompt::Unprocessed);
            window.focus(&self.prompt_focus);
            cx.notify();
            return;
        }
        let request = Request::SaveMergeFile(self.file.clone(), self.result.read(cx).text_owned());
        if matches!(
            self.owner
                .update(cx, |dialog, cx| dialog.request(request, cx)),
            Ok(true)
        ) {
            self.saving = true;
            self.error = None;
            self.prompt = None;
        }
        cx.notify();
    }

    fn accept_side(&mut self, side: Side, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let text = match side {
            Side::Yours => self.yours.read(cx),
            Side::Theirs => self.theirs.read(cx),
        }
        .text_owned();
        self.result
            .update(cx, |editor, cx| editor.replace_document(&text, cx));
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.prompt.take() {
            Some(Prompt::Discard) => window.remove_window(),
            Some(Prompt::Unprocessed) => self.save(true, window, cx),
            None => {}
        }
    }
}

fn text_hash(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn editor_pane(title: &str, editor: Entity<Editor>) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .border_1()
        .border_color(rgb(BORDER))
        .child(
            div()
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .bg(rgb(CHROME))
                .child(title.to_owned()),
        )
        .child(div().flex_1().min_h_0().bg(rgb(PANEL)).child(editor))
}

impl Render for MergeEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().id("merge-editor").child(crate::modal::drag_region()).relative().size_full().flex().flex_col().bg(rgb(CHROME)).text_color(rgb(TEXT)).font_family("Inter").text_size(px(13.))
            .track_focus(&self.focus).key_context("MergeFile")
            .on_action(cx.listener(|this, _: &Close, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &Apply, window, cx| this.save(false, window, cx)))
            .child(div().h(px(42.)).px(px(12.)).flex().items_center().gap(px(8.))
                .child(button("Accept Yours").on_click(cx.listener(|this, _, _, cx| this.accept_side(Side::Yours, cx))))
                .child(button("Accept Theirs").on_click(cx.listener(|this, _, _, cx| this.accept_side(Side::Theirs, cx))))
                .child(button(if self.show_base { "Show your version" } else { "Show base" }).on_click(cx.listener(|this, _, _, cx| { this.show_base = !this.show_base; cx.notify(); })))
                .child(div().flex_1().min_w_0().text_ellipsis().child(self.title.clone())))
            .child(div().flex().flex_1().min_h_0()
                .child(editor_pane(if self.show_base { "Base version" } else { "Your version" }, if self.show_base { self.base.clone() } else { self.yours.clone() }))
                .child(editor_pane("Result", self.result.clone()))
                .child(editor_pane("Changes from server", self.theirs.clone())))
            .child(div().h(px(48.)).flex().items_center().px(px(12.)).gap(px(10.))
                .child(div().flex_1().min_w_0().text_color(rgb(0xe68787)).text_ellipsis().child(self.error.clone().unwrap_or_default()))
                .child(button(if self.saving { "Applying…" } else { "Apply" }).on_click(cx.listener(|this, _, window, cx| this.save(false, window, cx))))
                .child(button("Cancel").on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))))
            .when_some(self.prompt, |view, prompt| {
                view.child(div().absolute().inset_0().flex().items_center().justify_center().bg(rgba(0x00000080))
                    .child(div().id("merge-prompt").track_focus(&self.prompt_focus).key_context("MergePrompt").w(px(490.)).p(px(20.)).flex().flex_col().gap(px(18.)).bg(rgb(CHROME)).border_1().border_color(rgb(0x50535a))
                        .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm(window, cx)))
                        .on_action(cx.listener(|this, _: &CancelPrompt, window, cx| { this.prompt = None; window.focus(&this.result.read(cx).focus); cx.notify(); }))
                        .child(match prompt { Prompt::Discard => "Are you sure you want to exit without applying changes?", Prompt::Unprocessed => "Conflict markers remain. Save changes and mark the conflict resolved anyway?" })
                        .child(div().flex().justify_end().gap(px(8.))
                            .child(button(match prompt { Prompt::Discard => "Discard Changes", Prompt::Unprocessed => "Apply Changes" }).on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))))
                            .child(button("Cancel").on_click(cx.listener(|this, _, window, cx| { this.prompt = None; window.focus(&this.result.read(cx).focus); cx.notify(); }))))))
            })
    }
}
