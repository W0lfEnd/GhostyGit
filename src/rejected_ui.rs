use crate::{
    modal::Ownership,
    ui::{Client, button, checkbox},
    worker::Request,
};
use gpui::{prelude::*, *};
use rustgit_client::push::{Rejected, UpdateMethod};

actions!(rejected_dialog, [Accept, Cancel, Next, Previous, Activate]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("PushRejected")),
        KeyBinding::new("enter", Accept, Some("PushRejected")),
        KeyBinding::new("tab", Next, Some("PushRejected")),
        KeyBinding::new("shift-tab", Previous, Some("PushRejected")),
        KeyBinding::new("space", Activate, Some("PushRejected")),
    ]);
}

pub struct PushRejected {
    ownership: Option<Ownership>,
    owner: WeakEntity<Client>,
    focus: FocusHandle,
    controls: [FocusHandle; 4],
    rejected: Option<Box<Rejected>>,
    choice: Option<UpdateMethod>,
    remember: bool,
}

impl PushRejected {
    pub fn new(
        owner: WeakEntity<Client>,
        rejected: Box<Rejected>,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls = std::array::from_fn(|_| cx.focus_handle());
        let focused = if rejected.merge_commits {
            3
        } else if rejected.preferred == UpdateMethod::Rebase {
            1
        } else {
            2
        };
        window.focus(&controls[focused]);
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            let retry = this
                .choice
                .zip(this.rejected.take())
                .map(|(method, rejected)| Request::RecoverPush {
                    rejected,
                    method,
                    remember: this.remember,
                });
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| client.rejected_push_closed(retry, cx));
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            focus: cx.focus_handle(),
            controls,
            rejected: Some(rejected),
            choice: None,
            remember: false,
        }
    }

    fn choose(&mut self, method: UpdateMethod, window: &mut Window) {
        self.choice = Some(method);
        window.remove_window();
    }
    fn accept(&mut self, _: &Accept, window: &mut Window, _: &mut Context<Self>) {
        if self.controls[3].is_focused(window) {
            window.remove_window();
            return;
        }
        let method = if self.controls[1].is_focused(window) {
            UpdateMethod::Merge
        } else if self.controls[2].is_focused(window) {
            UpdateMethod::Rebase
        } else {
            self.rejected.as_ref().unwrap().preferred
        };
        self.choose(method, window);
    }
    fn traverse(&self, delta: isize, window: &mut Window) {
        let current = self
            .controls
            .iter()
            .position(|focus| focus.is_focused(window))
            .unwrap_or(1);
        window.focus(&self.controls[(current as isize + delta).rem_euclid(4) as usize]);
    }
}

impl Render for PushRejected {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rejected = self.rejected.as_ref().unwrap();
        let branch = rejected.plan.source_label();
        let warning = rejected.merge_commits;
        div().id("push-rejected").relative().child(crate::modal::drag_region()).size_full().flex().flex_col().p(px(20.)).gap(px(16.))
            .bg(rgb(0x26282c)).text_color(rgb(0xbcbec4)).font_family("Inter").text_size(px(13.)).line_height(px(20.))
            .track_focus(&self.focus).key_context("PushRejected")
            .on_action(cx.listener(Self::accept))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, window, _| this.traverse(1, window)))
            .on_action(cx.listener(|this, _: &Previous, window, _| this.traverse(-1, window)))
            .on_action(cx.listener(|this, _: &Activate, window, cx| {
                if this.controls[0].is_focused(window) { this.remember = !this.remember; cx.notify(); } else { this.accept(&Accept, window, cx); }
            }))
            .child(div().text_size(px(14.)).font_weight(FontWeight::BOLD).child("Push Rejected"))
            .child(format!("Push of the current branch \"{branch}\" was rejected. Remote changes need to be merged before pushing."))
            .when(warning, |view| view.child("In this case merge is highly recommended, because there are non-pushed merge commits. Rebasing them can lead to problems."))
            .child(div().flex_1())
            .child(div().id("remember-update").flex().gap(px(8.)).track_focus(&self.controls[0])
                .child(checkbox(self.remember)).child(div().flex_1().min_w_0().child("Remember the update method and update silently in the future. Change this later in Settings | Version Control."))
                .on_click(cx.listener(|this, _, window, cx| { window.focus(&this.controls[0]); this.remember = !this.remember; cx.notify(); })))
            .child(div().flex().justify_end().gap(px(8.))
                .child(button("Merge").track_focus(&self.controls[1]).when(self.controls[1].is_focused(window), |button| button.border_color(rgb(0x3574f0)))
                    .on_click(cx.listener(|this, _, window, _| this.choose(UpdateMethod::Merge, window))))
                .child(button(if warning { "Rebase Anyway" } else { "Rebase" }).track_focus(&self.controls[2]).when(self.controls[2].is_focused(window), |button| button.border_color(rgb(0x3574f0)))
                    .on_click(cx.listener(|this, _, window, _| this.choose(UpdateMethod::Rebase, window))))
                .child(button("Cancel").track_focus(&self.controls[3]).when(self.controls[3].is_focused(window), |button| button.border_color(rgb(0x3574f0)))
                    .on_click(cx.listener(|_, _, window, _| window.remove_window()))))
    }
}
