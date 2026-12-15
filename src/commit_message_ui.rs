use super::*;
use crate::modal::{Ownership, enable_titlebar_drag, native_handle};

const TITLE: &str = "Edit Commit Message";
const DIALOG_WIDTH: f32 = 371.;
const DIALOG_HEIGHT: f32 = 175.;

actions!(commit_message, [AcceptMessage, CloseMessage]);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-enter", AcceptMessage, Some("CommitMessageDialog")),
        KeyBinding::new("enter", AcceptMessage, Some("InitialCommitConfirmation")),
        KeyBinding::new(
            "escape",
            CloseMessage,
            Some("CommitMessageDialog || InitialCommitConfirmation"),
        ),
    ]);
}

pub(super) struct Dialog {
    _ownership: Ownership,
    owner: WindowHandle<Client>,
    focus: FocusHandle,
    editor: Entity<Editor>,
    plan: Arc<HistoryEditPlan>,
    confirm_initial: bool,
    validation: Option<Task<()>>,
    error: Option<String>,
    request: Option<Request>,
}

impl Client {
    pub(in crate::ui) fn open_commit_message(
        &mut self,
        plan: Box<HistoryEditPlan>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.commit_context.message_window.is_some() {
            return;
        }
        let owner = self.main_window;
        let parent = native_handle(window);
        let dimensions = size(px(DIALOG_WIDTH), px(DIALOG_HEIGHT));
        let bounds = Bounds::new(
            window.bounds().center() - point(dimensions.width / 2., dimensions.height / 2.),
            dimensions,
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(dimensions),
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Dialog::new(owner, plan, parent, window, cx)),
        ) {
            Ok(dialog) => self.commit_context.message_window = Some(dialog),
            Err(error) => self.report_push_error(format!("Cannot open {TITLE}: {error}"), cx),
        }
    }
}

impl Dialog {
    fn new(
        owner: WindowHandle<Client>,
        plan: Box<HistoryEditPlan>,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        enable_titlebar_drag(window);
        let editor = cx.new(|cx| Editor::new("", true, cx).with_line_height(px(22.)));
        editor.update(cx, |editor, cx| {
            editor.set_text(plan.original_message.clone(), false, cx);
            editor.caret_to_start(cx);
        });
        let focus = cx.focus_handle();
        window.focus(if plan.initial_commit {
            &focus
        } else {
            &editor.read(cx).focus
        });
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!("COMMIT_MESSAGE opened id={}", plan.id());
        }
        let confirm_initial = plan.initial_commit;
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        cx.on_release(|dialog, cx| {
            let owner = dialog.owner;
            let request = dialog.request.take();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, window, cx| {
                    client.commit_context.message_window = None;
                    if let Some(request) = request {
                        if client.busy {
                            client.report_push_error(
                                "Wait for the current Git operation to finish.".into(),
                                cx,
                            );
                        } else {
                            client.request(request, cx);
                        }
                    }
                    if window.is_window_active() {
                        window.focus(&client.commit_context.log_focus);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            _ownership: Ownership::popup(window, parent),
            owner,
            focus,
            editor,
            plan: Arc::from(plan),
            confirm_initial,
            validation: None,
            error: None,
            request: None,
        }
    }

    fn accept(&mut self, _: &AcceptMessage, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_initial {
            self.confirm_initial = false;
            window.focus(&self.editor.read(cx).focus);
            cx.notify();
            return;
        }
        let message = self.editor.read(cx).snapshot();
        if message.trim().is_empty() || self.validation.is_some() {
            return;
        }
        let Some(repo) = self
            .owner
            .read(cx)
            .ok()
            .and_then(|owner| owner.repo.clone())
        else {
            return;
        };
        let root = repo.root.clone();
        let plan = self.plan.clone();
        let validation = cx.background_spawn(async move { repo.validate_history_edit(&plan) });
        self.error = None;
        self.validation = Some(cx.spawn_in(window, async move |this, cx| {
            let result = validation.await;
            let _ = this.update_in(cx, move |this, window, cx| {
                this.validation.take();
                this.error = match result {
                    Err(error) => Some(error.to_string()),
                    Ok(()) => match this.owner.read(cx) {
                        Ok(owner) if owner.repo.as_ref().is_some_and(|repo| repo.root == root) => {
                            if owner.busy {
                                Some("Wait for the current Git operation to finish.".into())
                            } else {
                                let current = this.editor.read(cx).snapshot();
                                if current == message {
                                    this.request = Some(Request::ApplyHistoryEdit(
                                        this.plan.clone(),
                                        Some(current.as_str().to_owned()),
                                    ));
                                    window.remove_window();
                                }
                                None
                            }
                        }
                        _ => Some("The repository changed. Open the commit menu again.".into()),
                    },
                };
                if let Some(error) = &this.error
                    && std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some()
                {
                    rustgit_client::diagnostic!("COMMIT_MESSAGE validation error={error}");
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_submit = self.confirm_initial
            || self.validation.is_none() && !self.editor.read(cx).snapshot().trim().is_empty();
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .text_color(rgb(0xd1d3d9))
            .font_family("Inter")
            .text_size(px(13.))
            .key_context(if self.confirm_initial {
                "InitialCommitConfirmation"
            } else {
                "CommitMessageDialog"
            })
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::accept))
            .on_action(cx.listener(|_, _: &CloseMessage, window, _| window.remove_window()))
            .child(
                div()
                    .relative()
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .pl(px(12.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon("app-logo"))
                    .child(TITLE)
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("close-message")
                            .occlude()
                            .w(px(32.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|view| view.bg(rgb(0xc42b1c)))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(icon("close"))
                            .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                    ),
            )
            .child(if self.confirm_initial {
                div()
                    .flex_1()
                    .p(px(18.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Editing Initial Commit"),
                    )
                    .child(
                        div()
                            .mt(px(10.))
                            .child("Are you sure you want to edit the initial commit?"),
                    )
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px(px(12.))
                    .pt(px(8.))
                    .child(
                        div().h(px(29.)).flex().items_center().child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(format!(
                                    "Edit message for commit {} by {}",
                                    &self.plan.id()[..8],
                                    self.plan.author
                                )),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .px(px(1.))
                            .border_1()
                            .border_color(rgb(if self.error.is_some() {
                                0xe55765
                            } else {
                                CHROME
                            }))
                            .font_family("JetBrains Mono")
                            .text_color(rgb(0xbcbec4))
                            .child(self.editor.clone()),
                    )
            })
            .when_some(self.error.as_ref(), |view, error| {
                view.child(
                    div()
                        .flex_none()
                        .px(px(12.))
                        .pt(px(5.))
                        .text_size(px(11.))
                        .text_color(rgb(0xf78c91))
                        .child(error.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(12.))
                    .px(px(15.))
                    .py(px(11.))
                    .child(
                        div()
                            .id("submit-message")
                            .occlude()
                            .w(px(72.))
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .border_1()
                            .bg(rgb(if can_submit { 0x3871e1 } else { 0x2b2d31 }))
                            .border_color(rgb(if can_submit { 0x3871e1 } else { 0x383b40 }))
                            .text_color(rgb(if can_submit { 0xffffff } else { MUTED }))
                            .when(can_submit, |view| view.hover(|view| view.bg(rgb(0x4478e1))))
                            .child(if self.confirm_initial {
                                "Continue"
                            } else {
                                "OK"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.accept(&AcceptMessage, window, cx)
                            })),
                    )
                    .child(
                        button("Cancel")
                            .w(px(72.))
                            .h(px(24.))
                            .px_0()
                            .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                    ),
            )
    }
}
