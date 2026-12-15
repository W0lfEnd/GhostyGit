use crate::{
    input::{Editor, Submitted},
    modal::Ownership,
    ui::{Client, button, checkbox},
    worker::Request,
};
use gpui::{prelude::*, *};

actions!(unstash_dialog, [Accept, Cancel, Next, Previous, Activate]);
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("Unstash")),
        KeyBinding::new("escape", Cancel, Some("Unstash")),
        KeyBinding::new("tab", Next, Some("Unstash")),
        KeyBinding::new("shift-tab", Previous, Some("Unstash")),
        KeyBinding::new("space", Activate, Some("Unstash")),
    ]);
}
pub struct UnstashDialog {
    ownership: Option<Ownership>,
    owner: WeakEntity<Client>,
    focus: FocusHandle,
    controls: [FocusHandle; 4],
    entry: rustgit_client::stash::Stash,
    title: SharedString,
    current: String,
    branch: Entity<Editor>,
    pop: bool,
    reinstate: bool,
    request: Option<Request>,
}
impl UnstashDialog {
    pub fn new(
        owner: WeakEntity<Client>,
        entry: rustgit_client::stash::Stash,
        title: SharedString,
        current: String,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let branch = cx.new(|cx| Editor::new("", false, cx));
        cx.observe(&branch, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&branch, window, |this, _, _: &Submitted, window, cx| {
            this.accept(&Accept, window, cx)
        })
        .detach();
        window.focus(&branch.read(cx).focus);
        let controls = std::array::from_fn(|_| cx.focus_handle());
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            let request = this.request.take();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| client.unstash_closed(request, cx));
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            focus: cx.focus_handle(),
            controls,
            entry,
            title,
            current,
            branch,
            pop: false,
            reinstate: false,
            request: None,
        }
    }
    fn accept(&mut self, _: &Accept, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls[3].is_focused(window) {
            window.remove_window();
            return;
        }
        let branch = self.branch.read(cx).text().trim().to_owned();
        self.request = Some(Request::RestoreStash {
            id: self.entry.id.clone(),
            entry: (!self.entry.selector.is_empty()).then(|| self.entry.clone()),
            pop: self.pop,
            reinstate_index: self.reinstate,
            finish: false,
            branch: (!branch.is_empty()).then_some(branch),
            expected_branch: self.current.clone(),
        });
        window.remove_window();
    }
    fn traverse(&self, delta: isize, window: &mut Window, cx: &Context<Self>) {
        let mut handles = vec![self.branch.read(cx).focus.clone()];
        if self.branch.read(cx).text().trim().is_empty() {
            handles.extend_from_slice(&self.controls[..2]);
        }
        handles.extend_from_slice(&self.controls[2..]);
        let current = handles
            .iter()
            .position(|handle| handle.is_focused(window))
            .unwrap_or(0);
        window.focus(
            &handles[(current as isize + delta).rem_euclid(handles.len() as isize) as usize],
        );
    }
}
impl Render for UnstashDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let branching = !self.branch.read(cx).text().trim().is_empty();
        div()
            .id("unstash-dialog")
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
            .key_context("Unstash")
            .on_action(cx.listener(Self::accept))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, window, cx| this.traverse(1, window, cx)))
            .on_action(cx.listener(|this, _: &Previous, window, cx| this.traverse(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Activate, window, cx| {
                if this.controls[0].is_focused(window) {
                    this.pop = !this.pop;
                    cx.notify();
                } else if this.controls[1].is_focused(window) {
                    this.reinstate = !this.reinstate;
                    cx.notify();
                } else if this.controls[2].is_focused(window) || this.controls[3].is_focused(window)
                {
                    this.accept(&Accept, window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(14.))
                    .child(self.title.clone()),
            )
            .child(format!("Current branch: {}", self.current))
            .child(
                div()
                    .h(px(28.))
                    .flex()
                    .gap(px(12.))
                    .items_center()
                    .child("As new branch:")
                    .child(
                        div()
                            .flex_1()
                            .h(px(28.))
                            .px(px(6.))
                            .py(px(3.))
                            .border_1()
                            .border_color(rgb(0x40434a))
                            .child(self.branch.clone()),
                    ),
            )
            .child(
                div()
                    .id("pop-stash")
                    .flex()
                    .gap(px(8.))
                    .track_focus(&self.controls[0])
                    .when(branching, |view| view.opacity(0.45))
                    .child(checkbox(self.pop))
                    .child("Pop stash")
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if !matches!(event, ClickEvent::Mouse(_)) {
                            return;
                        }
                        if !branching {
                            window.focus(&this.controls[0]);
                            this.pop = !this.pop;
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .id("reinstate-index")
                    .flex()
                    .gap(px(8.))
                    .track_focus(&self.controls[1])
                    .when(branching, |view| view.opacity(0.45))
                    .child(checkbox(self.reinstate))
                    .child("Reinstate index")
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if !matches!(event, ClickEvent::Mouse(_)) {
                            return;
                        }
                        if !branching {
                            window.focus(&this.controls[1]);
                            this.reinstate = !this.reinstate;
                            cx.notify();
                        }
                    })),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button(if branching {
                            "Branch"
                        } else if self.pop {
                            "Pop"
                        } else {
                            "Apply"
                        })
                        .bg(rgb(0x2f5eb9))
                        .track_focus(&self.controls[2])
                        .on_click(
                            cx.listener(|this, _, window, cx| this.accept(&Accept, window, cx)),
                        ),
                    )
                    .child(
                        button("Cancel")
                            .track_focus(&self.controls[3])
                            .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                    ),
            )
    }
}
