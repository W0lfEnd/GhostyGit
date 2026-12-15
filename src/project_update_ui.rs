use super::*;
use crate::modal::{Ownership, native_handle};
use rustgit_client::project_update::{Operation, Plan};

actions!(
    project_update,
    [Accept, Cancel, Next, Previous, ChangeMethod, Activate, Help]
);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("ProjectUpdate")),
        KeyBinding::new("space", Activate, Some("ProjectUpdate")),
        KeyBinding::new("escape", Cancel, Some("ProjectUpdate")),
        KeyBinding::new("tab", Next, Some("ProjectUpdate")),
        KeyBinding::new("shift-tab", Previous, Some("ProjectUpdate")),
        KeyBinding::new("up", ChangeMethod, Some("ProjectUpdate")),
        KeyBinding::new("down", ChangeMethod, Some("ProjectUpdate")),
        KeyBinding::new("f1", Help, Some("ProjectUpdate")),
    ]);
}

const UPDATE: &str = "Update Project";
const RESET: &str = "Reset to the Remote Branch";
const NO_UPSTREAM: &str = "Configure a tracked remote branch before updating the project.";

impl Client {
    pub(super) fn open_project_update(
        &mut self,
        plan: Option<Box<Plan>>,
        preferences: PushPreferences,
        force_show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let method = preferences.update_method.unwrap_or_default();
        let skip = preferences.skip_update_dialog;
        if skip && !force_show {
            if let Some(plan) = plan {
                self.request(
                    Request::UpdateProject(
                        plan,
                        Operation::Update {
                            method,
                            skip_dialog: skip,
                            approval: None,
                        },
                    ),
                    cx,
                );
            } else {
                self.report_push_error(NO_UPSTREAM.into(), cx);
            }
            return;
        }
        let owner = cx.weak_entity();
        let parent = native_handle(window);
        let size = size(px(602.), px(164.));
        let bounds = Bounds::new(
            window.bounds().center() - point(size.width / 2., size.height / 2.),
            size,
        );
        self.popup = None;
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(UPDATE.into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_minimizable: false,
                is_resizable: false,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| UpdateDialog::new(owner, plan, method, skip, parent, window, cx))
            },
        ) {
            Ok(dialog) => self.project_update_window = Some(dialog),
            Err(error) => {
                self.report_push_error(format!("Cannot open Update Project: {error}"), cx)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Options,
    Reset,
    Help,
}

const METHOD: usize = 0;
const HELP: usize = 1;
const SKIP: usize = 2;
const RESET_BUTTON: usize = 3;
const OK: usize = 4;
const CANCEL: usize = 5;

pub(super) struct UpdateDialog {
    ownership: Option<Ownership>,
    plan: Option<Box<Plan>>,
    method: UpdateMethod,
    skip: bool,
    view: View,
    controls: [FocusHandle; 6],
    choice: Option<Operation>,
}

impl UpdateDialog {
    fn new(
        owner: WeakEntity<Client>,
        plan: Option<Box<Plan>>,
        method: UpdateMethod,
        skip: bool,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls = std::array::from_fn(|_| cx.focus_handle());
        window.focus(&controls[OK]);
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(move |this, cx| {
            this.ownership.take();
            let choice = this.choice.take();
            let plan = this.plan.take();
            let owner = owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| {
                    client.project_update_window = None;
                    client.nav.restore_focus = true;
                    if let Some(choice) = choice {
                        if let Some(plan) = plan {
                            client.request(Request::UpdateProject(plan, choice), cx);
                        } else {
                            client.report_push_error(NO_UPSTREAM.into(), cx);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            plan,
            method,
            skip,
            view: View::Options,
            controls,
            choice: None,
        }
    }

    fn focused(&self, window: &Window) -> usize {
        self.controls
            .iter()
            .position(|control| control.is_focused(window))
            .unwrap_or(OK)
    }

    fn traverse(&self, window: &mut Window, delta: isize) {
        let current = self.focused(window);
        let index = match self.view {
            View::Options => {
                (current as isize + delta).rem_euclid(self.controls.len() as isize) as usize
            }
            View::Reset => {
                if current == OK {
                    CANCEL
                } else {
                    OK
                }
            }
            View::Help => OK,
        };
        window.focus(&self.controls[index]);
    }

    fn show(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.view = view;
        window.set_window_title(match view {
            View::Options => UPDATE,
            View::Reset => RESET,
            View::Help => "Help",
        });
        if view == View::Reset {
            window.resize(size(px(370.), px(146.)));
        }
        window.focus(&self.controls[OK]);
        cx.notify();
    }

    fn activate(&mut self, control: usize, window: &mut Window, cx: &mut Context<Self>) {
        match (self.view, control) {
            (View::Options, METHOD) => self.change_method(window, cx),
            (View::Options, HELP) => self.show(View::Help, window, cx),
            (View::Options, SKIP) => {
                self.skip = !self.skip;
                window.focus(&self.controls[SKIP]);
                cx.notify();
            }
            (View::Options, RESET_BUTTON) if self.plan.is_some() => {
                self.show(View::Reset, window, cx)
            }
            (View::Options, RESET_BUTTON) | (View::Reset, OK) => {
                self.choice = Some(Operation::Reset);
                window.remove_window();
            }
            (View::Options, OK) => {
                self.choice = Some(Operation::Update {
                    method: self.method,
                    skip_dialog: self.skip,
                    approval: None,
                });
                window.remove_window();
            }
            (View::Help, OK | CANCEL) => self.show(View::Options, window, cx),
            (_, CANCEL) => window.remove_window(),
            _ => {}
        }
    }

    fn change_method(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.method = match self.method {
            UpdateMethod::Merge => UpdateMethod::Rebase,
            UpdateMethod::Rebase => UpdateMethod::Merge,
        };
        window.focus(&self.controls[METHOD]);
        cx.notify();
    }

    fn command(
        &self,
        label: &'static str,
        control: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button(label)
            .h(px(24.))
            .track_focus(&self.controls[control])
            .when(control == OK, |view| {
                view.min_w(px(72.))
                    .bg(rgb(0x326dde))
                    .text_color(rgb(0xffffff))
            })
            .when(self.controls[control].is_focused(window), |view| {
                view.border_color(rgb(0x71a1fe))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.activate(control, window, cx)))
    }

    fn options(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let methods = [
            (
                UpdateMethod::Merge,
                "Merge incoming changes into the current branch",
            ),
            (
                UpdateMethod::Rebase,
                "Rebase the current branch on top of incoming changes",
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .track_focus(&self.controls[METHOD])
            .children(
                methods
                    .into_iter()
                    .enumerate()
                    .map(|(index, (method, label))| {
                        let checked = self.method == method;
                        div()
                            .id(("update-method", index))
                            .h(px(25.))
                            .px(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .size(px(17.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(if checked { 0x326dde } else { 0x53565c }))
                                    .bg(rgb(if checked { 0x326dde } else { 0x2a2c30 }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(checked, |view| {
                                        view.child(
                                            div().size(px(5.)).rounded_full().bg(rgb(0xffffff)),
                                        )
                                    }),
                            )
                            .child(label)
                            .when(
                                checked && self.controls[METHOD].is_focused(window),
                                |view| view.text_color(rgb(0xffffff)),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.method = method;
                                window.focus(&this.controls[METHOD]);
                                cx.notify();
                            }))
                    }),
            )
    }
}

impl Render for UpdateDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reset = self.view == View::Reset;
        let title = match self.view {
            View::Options => UPDATE,
            View::Reset => RESET,
            View::Help => "Update Project Help",
        };
        let body = match self.view {
            View::Options => self.options(window, cx),
            View::Reset => {
                let plan = self.plan.as_ref().expect("reset target");
                div()
                    .flex().gap(px(12.))
                    .child(img(ImageSource::Resource(Resource::Embedded("warning-dialog".into())))
                        .size(px(28.)).flex_shrink_0())
                    .child(div().min_w_0().flex_1().flex().flex_col().gap(px(7.))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(title))
                        .child(format!(
                            "Do you want to reset local branch '{}' to '{}'? Local commits will be dropped",
                            plan.branch, plan.upstream_name()
                        )))
            }
            View::Help => div().px(px(4.)).child(
                "Update Project fetches your tracked remote branch. Merge integrates incoming changes. Rebase reapplies your local commits on top of them. Shift-click Update Project to reopen this dialog."
            ),
        };
        div()
            .size_full()
            .relative()
            .bg(rgb(if reset { CHROME } else { PANEL }))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .key_context("ProjectUpdate")
            .flex()
            .flex_col()
            .px(px(16.))
            .pb(px(12.))
            .when(reset, |view| view.p(px(20.)).line_height(px(17.)))
            .on_action(cx.listener(|this, _: &Accept, window, cx| {
                let focused = this.focused(window);
                let control = if matches!(focused, METHOD | SKIP) {
                    OK
                } else {
                    focused
                };
                this.activate(control, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Activate, window, cx| {
                this.activate(this.focused(window), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &Cancel, window, cx| this.activate(CANCEL, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Next, window, _| this.traverse(window, 1)))
            .on_action(cx.listener(|this, _: &Previous, window, _| this.traverse(window, -1)))
            .on_action(cx.listener(|this, _: &ChangeMethod, window, cx| {
                if this.view == View::Options && this.focused(window) == METHOD {
                    this.change_method(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Help, window, cx| {
                if this.view == View::Options {
                    this.show(View::Help, window, cx);
                }
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(34.))
                    .window_control_area(WindowControlArea::Drag),
            )
            .when(!reset, |view| {
                view.child(
                    div()
                        .h(px(34.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(icon("app-logo"))
                        .child(title),
                )
            })
            .when(reset, |view| {
                view.child(div().absolute().top(px(2.)).right(px(2.)).child(
                    tool("close", "Close Dialog").on_click(
                        cx.listener(|this, _, window, cx| this.activate(CANCEL, window, cx)),
                    ),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when(!reset, |view| view.pt(px(15.)))
                    .child(body),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(self.view == View::Options, |view| {
                        view.child(
                            self.command("?", HELP, window, cx)
                                .w(px(23.))
                                .px_0()
                                .rounded_full()
                                .tooltip(|_, cx| cx.new(|_| Hint("Help".into())).into()),
                        )
                        .child(
                            div()
                                .id("skip-update-dialog")
                                .track_focus(&self.controls[SKIP])
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .when(self.controls[SKIP].is_focused(window), |view| {
                                    view.text_color(rgb(0xffffff))
                                })
                                .child(checkbox(self.skip))
                                .child("Don't show again")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.activate(SKIP, window, cx)
                                })),
                        )
                        .child(div().w(px(8.)))
                        .child(self.command(
                            RESET,
                            RESET_BUTTON,
                            window,
                            cx,
                        ))
                    })
                    .child(div().flex_1())
                    .child(self.command("OK", OK, window, cx))
                    .when(self.view != View::Help, |view| {
                        view.child(
                            self.command("Cancel", CANCEL, window, cx)
                                .when(reset, |view| view.w(px(80.))),
                        )
                    }),
            )
    }
}
