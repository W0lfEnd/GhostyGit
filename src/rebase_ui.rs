use crate::{
    modal::Ownership,
    ui::{Client, button},
    worker::Request,
};
use gpui::{prelude::*, *};
use rustgit_client::{
    project_update::{Operation, Plan},
    push::{RebaseConfirmation, RebaseWarning, Recovery, UpdateMethod},
};

actions!(rebase_dialog, [Accept, Cancel, Next, Previous]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("RebaseWarning")),
        KeyBinding::new("enter", Accept, Some("RebaseWarning")),
        KeyBinding::new("space", Accept, Some("RebaseWarning")),
        KeyBinding::new("tab", Next, Some("RebaseWarning")),
        KeyBinding::new("shift-tab", Previous, Some("RebaseWarning")),
    ]);
}

pub struct RebaseDialog {
    ownership: Option<Ownership>,
    owner: WeakEntity<Client>,
    focus: FocusHandle,
    controls: Vec<FocusHandle>,
    confirmation: Option<Box<RebaseConfirmation>>,
    continuation: Option<Continuation>,
    retry: Option<Request>,
}

pub(crate) enum Continuation {
    Push(Box<Recovery>),
    Project(Box<Plan>, bool),
}

impl RebaseDialog {
    pub fn title(warning: RebaseWarning) -> &'static str {
        match warning {
            RebaseWarning::MergeCommits => "Rebasing Merge Commits",
            RebaseWarning::PublishedCommits => "Rebasing Published Commit",
        }
    }

    pub fn new(
        owner: WeakEntity<Client>,
        continuation: Continuation,
        confirmation: Box<RebaseConfirmation>,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let count = if confirmation.warning == RebaseWarning::MergeCommits {
            3
        } else {
            2
        };
        let controls: Vec<_> = (0..count).map(|_| cx.focus_handle()).collect();
        window.focus(&controls[1]);
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            let retry = this.retry.take();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| client.rebase_warning_closed(retry, cx));
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            focus: cx.focus_handle(),
            controls,
            continuation: Some(continuation),
            confirmation: Some(confirmation),
            retry: None,
        }
    }

    fn choose(&mut self, index: usize, window: &mut Window) {
        if index == self.controls.len() - 1 {
            window.remove_window();
            return;
        }
        let Some(confirmation) = self.confirmation.take() else {
            return;
        };
        let merge = confirmation.warning == RebaseWarning::MergeCommits && index == 0;
        self.retry = self
            .continuation
            .take()
            .map(|continuation| match continuation {
                Continuation::Push(mut recovery) => {
                    if merge {
                        recovery.merge_instead();
                    } else {
                        recovery.confirm(*confirmation);
                    }
                    Request::ResumePush(recovery)
                }
                Continuation::Project(plan, skip_dialog) => Request::UpdateProject(
                    plan,
                    Operation::Update {
                        method: if merge {
                            UpdateMethod::Merge
                        } else {
                            UpdateMethod::Rebase
                        },
                        skip_dialog,
                        approval: Some(confirmation),
                    },
                ),
            });
        window.remove_window();
    }

    fn traverse(&self, delta: isize, window: &mut Window) {
        let current = self
            .controls
            .iter()
            .position(|control| control.is_focused(window))
            .unwrap_or(1);
        window.focus(
            &self.controls
                [(current as isize + delta).rem_euclid(self.controls.len() as isize) as usize],
        );
    }
}

impl Render for RebaseDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let warning = self
            .confirmation
            .as_ref()
            .map_or(RebaseWarning::PublishedCommits, |confirmation| {
                confirmation.warning
            });
        let message = match warning {
            RebaseWarning::PublishedCommits => {
                "You are trying to rebase some commits already pushed to a protected branch.\nRebasing them would duplicate commits, which is not recommended and most likely unwanted."
            }
            RebaseWarning::MergeCommits => {
                "You are about to rebase a merge commit with conflicts.\n\nChoose 'Merge' if you don't want to resolve conflicts again, or you still can rebase if you want to linearize the history."
            }
        };
        let labels: &[&str] = if warning == RebaseWarning::MergeCommits {
            &["Merge", "Rebase", "Cancel"]
        } else {
            &["Rebase Anyway", "Cancel"]
        };
        div()
            .id("rebase-warning")
            .relative()
            .child(crate::modal::drag_region())
            .size_full()
            .flex()
            .flex_col()
            .p(px(20.))
            .gap(px(16.))
            .bg(rgb(0x26282c))
            .text_color(rgb(0xbcbec4))
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(20.))
            .track_focus(&self.focus)
            .key_context("RebaseWarning")
            .on_action(cx.listener(|this, _: &Accept, window, _| {
                let selected = this
                    .controls
                    .iter()
                    .position(|control| control.is_focused(window))
                    .unwrap_or(1);
                this.choose(selected, window);
            }))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, window, _| this.traverse(1, window)))
            .on_action(cx.listener(|this, _: &Previous, window, _| this.traverse(-1, window)))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .items_center()
                    .child(
                        img(ImageSource::Resource(Resource::Embedded(
                            "warning-dialog".into(),
                        )))
                        .size(px(28.)),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::BOLD)
                            .child(Self::title(warning)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(message))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .children(labels.iter().enumerate().map(|(index, label)| {
                        button(label)
                            .track_focus(&self.controls[index])
                            .when(self.controls[index].is_focused(window), |button| {
                                button.border_color(rgb(0x3574f0))
                            })
                            .on_click(
                                cx.listener(move |this, _, window, _| this.choose(index, window)),
                            )
                    })),
            )
    }
}
