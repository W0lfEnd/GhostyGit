use crate::{
    modal::Ownership,
    push_ui::PushDialog,
    ui::{button, checkbox, icon},
};
use gpui::{prelude::*, *};

actions!(force_dialog, [Accept, Cancel, Next, Previous, Activate]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("ForceDialog")),
        KeyBinding::new("enter", Accept, Some("ForceDialog")),
        KeyBinding::new("tab", Next, Some("ForceDialog")),
        KeyBinding::new("shift-tab", Previous, Some("ForceDialog")),
        KeyBinding::new("space", Activate, Some("ForceDialog")),
        KeyBinding::new("escape", Cancel, Some("ForceMenu")),
        KeyBinding::new("enter", Accept, Some("ForceMenu")),
        KeyBinding::new("space", Accept, Some("ForceMenu")),
    ]);
}

pub struct ForceConfirm {
    ownership: Option<Ownership>,
    owner: WindowHandle<PushDialog>,
    focus: FocusHandle,
    controls: [FocusHandle; 3],
    branch: String,
    remember: bool,
    approved: bool,
}

impl ForceConfirm {
    pub fn height(branch: &str, window: &Window) -> Pixels {
        let (message, target) = message(branch);
        let runs = [0..target.start, target.clone(), target.end..message.len()].map(|range| {
            let mut face = font("Inter");
            if range == target {
                face.weight = FontWeight::SEMIBOLD;
            }
            TextRun {
                len: range.len(),
                font: face,
                color: rgb(0xbcbec4).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }
        });
        let lines = window
            .text_system()
            .shape_text(message.into(), px(13.), &runs, Some(px(363.)), None)
            .map(|lines| {
                lines
                    .iter()
                    .map(|line| line.wrap_boundaries.len() + 1)
                    .sum::<usize>()
            })
            .unwrap_or(3);
        px(153. + 17. * lines.max(1) as f32)
    }

    pub fn new(
        owner: WindowHandle<PushDialog>,
        branch: String,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls = [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()];
        window.focus(&controls[1]);
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let (owner, approved, remember) = (this.owner, this.approved, this.remember);
            cx.defer(move |cx| {
                let _ = owner.update(cx, |parent, window, cx| {
                    parent.force_closed(approved, remember, window, cx)
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            focus: cx.focus_handle(),
            controls,
            branch,
            remember: false,
            approved: false,
        }
    }

    fn accept(&mut self, _: &Accept, window: &mut Window, _: &mut Context<Self>) {
        self.approved = !self.controls[2].is_focused(window);
        window.remove_window();
    }

    fn traverse(&self, delta: isize, window: &mut Window) {
        let index = self
            .controls
            .iter()
            .position(|control| control.is_focused(window))
            .unwrap_or(1);
        window.focus(&self.controls[(index as isize + delta).rem_euclid(3) as usize]);
    }
}

impl Render for ForceConfirm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (message, target) = message(&self.branch);
        div()
            .id("force-confirm")
            .size_full()
            .relative()
            .bg(rgb(0x26282c))
            .text_color(rgb(0xbcbec4))
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(17.))
            .track_focus(&self.focus)
            .key_context("ForceDialog")
            .on_action(cx.listener(Self::accept))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, window, _| this.traverse(1, window)))
            .on_action(cx.listener(|this, _: &Previous, window, _| this.traverse(-1, window)))
            .on_action(cx.listener(|this, _: &Activate, window, cx| {
                if this.controls[0].is_focused(window) {
                    this.remember = !this.remember;
                    cx.notify();
                } else {
                    this.accept(&Accept, window, cx);
                }
            }))
            .child(crate::modal::drag_region())
            .child(
                div().absolute().left(px(20.)).top(px(20.)).child(
                    img(ImageSource::Resource(Resource::Embedded(
                        "warning-dialog".into(),
                    )))
                    .size(px(28.)),
                ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(60.))
                    .top(px(20.))
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .child("Force Push"),
            )
            .child(
                div()
                    .absolute()
                    .left(px(60.))
                    .right(px(17.))
                    .top(px(46.))
                    .child(StyledText::new(message).with_highlights([(
                        target,
                        HighlightStyle {
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    )])),
            )
            .child(
                div()
                    .id("force-remember")
                    .absolute()
                    .left(px(60.))
                    .top(window.viewport_size().height - px(91.))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .track_focus(&self.controls[0])
                    .child(checkbox(self.remember))
                    .child("Don't warn about this target")
                    .when(self.controls[0].is_focused(window), |d| {
                        d.border_1().border_color(rgb(0x3574f0))
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.remember = !this.remember;
                        window.focus(&this.controls[0]);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .absolute()
                    .right(px(20.))
                    .bottom(px(18.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .w(px(126.))
                            .h(px(32.))
                            .border_1()
                            .p(px(1.))
                            .rounded(px(6.))
                            .border_color(gpui::transparent_black())
                            .when(self.controls[1].is_focused(window), |d| {
                                d.border_color(rgb(0x3574f0))
                            })
                            .child(
                                button("Force Push")
                                    .w(px(122.))
                                    .px_0()
                                    .track_focus(&self.controls[1])
                                    .bg(rgb(0x3574f0))
                                    .border_color(rgb(0x3574f0))
                                    .text_color(rgb(0xffffff))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .on_click(cx.listener(|this, _, window, _| {
                                        this.approved = true;
                                        window.remove_window();
                                    })),
                            ),
                    )
                    .child(
                        button("Cancel")
                            .w(px(80.))
                            .px_0()
                            .track_focus(&self.controls[2])
                            .when(self.controls[2].is_focused(window), |d| {
                                d.border_color(rgb(0x3574f0))
                            })
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                div()
                    .id("close-force")
                    .occlude()
                    .absolute()
                    .right(px(5.))
                    .top(px(5.))
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("close"))
                    .on_click(|_, window, _| window.remove_window()),
            )
    }
}

fn message(branch: &str) -> (String, std::ops::Range<usize>) {
    let target = format!("'{branch}'");
    let start = "You're going to force push to ".len();
    (
        format!(
            "You're going to force push to {target}. It may overwrite commits at the remote. Are you sure you want to proceed?"
        ),
        start..start + target.len(),
    )
}

pub struct ForceMenu {
    ownership: Option<Ownership>,
    owner: WindowHandle<PushDialog>,
    focus: FocusHandle,
    allowed: bool,
    chosen: bool,
}

impl ForceMenu {
    pub fn new(
        owner: WindowHandle<PushDialog>,
        allowed: bool,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        cx.observe_window_activation(window, |_, window, _| {
            if !window.is_window_active() {
                window.remove_window();
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            this.ownership.take();
            let (owner, chosen) = (this.owner, this.chosen);
            cx.defer(move |cx| {
                let _ = owner.update(cx, |parent, window, cx| {
                    parent.force_menu_closed(chosen, window, cx)
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::popup(window, parent)),
            owner,
            focus,
            allowed,
            chosen: false,
        }
    }
}

impl Render for ForceMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("force-menu")
            .size_full()
            .px(px(8.))
            .py(px(8.))
            .rounded(px(6.))
            .bg(rgb(0x191a1c))
            .text_size(px(13.))
            .font_family("Inter")
            .line_height(px(24.))
            .track_focus(&self.focus)
            .key_context("ForceMenu")
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Accept, window, _| {
                if this.allowed {
                    this.chosen = true;
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .id("force-menu-item")
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(3.))
                    .text_color(rgb(if self.allowed { 0xbcbec4 } else { 0x5a5d63 }))
                    .child("Force Push")
                    .when(self.allowed, |d| d.bg(rgb(0x2a4371)))
                    .on_click(cx.listener(|this, _, window, _| {
                        if this.allowed {
                            this.chosen = true;
                            window.remove_window();
                        }
                    })),
            )
    }
}
