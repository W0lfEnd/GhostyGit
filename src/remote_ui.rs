use crate::{
    input::{Editor, Submitted},
    modal::Ownership,
    push_ui::PushDialog,
    ui::{button, checkbox, icon},
    worker::{Request, Response},
};
use gpui::{prelude::*, *};
use rustgit_client::{git::GitError, push::valid_ref_name};

const PANEL: u32 = 0x191a1c;
const TEXT: u32 = 0xbcbec4;
actions!(
    remote_dialog,
    [Accept, Cancel, NextField, PreviousField, Activate]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("RemoteDialog")),
        KeyBinding::new("enter", Accept, Some("RemoteDialog")),
        KeyBinding::new("tab", NextField, Some("RemoteDialog")),
        KeyBinding::new("shift-tab", PreviousField, Some("RemoteDialog")),
        KeyBinding::new("space", Activate, Some("RemoteControl")),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    Name,
    Url,
}

pub struct DefineRemote {
    owner: WeakEntity<PushDialog>,
    ownership: Option<Ownership>,
    name: Entity<Editor>,
    url: Entity<Editor>,
    focus: FocusHandle,
    controls: [FocusHandle; 3],
    remotes: Vec<String>,
    fetch: bool,
    loading: bool,
    confirmed: bool,
    validation_started: bool,
    error: Option<(Field, String)>,
    access_error: bool,
    pending: Option<(String, String)>,
}

impl DefineRemote {
    pub fn new(
        owner: WeakEntity<PushDialog>,
        remotes: Vec<String>,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            let mut editor = Editor::new("", false, cx);
            editor.set_text("origin".into(), false, cx);
            editor
        });
        let url = cx.new(|cx| Editor::new("", false, cx));
        let focus = cx.focus_handle();
        let controls = [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()];
        for (editor, field) in [(&name, Field::Name), (&url, Field::Url)] {
            cx.observe(editor, move |this, _, cx| this.changed(field, cx))
                .detach();
            cx.subscribe_in(editor, window, |this, _, _: &Submitted, window, cx| {
                this.accept(&Accept, window, cx)
            })
            .detach();
            let handle = editor.read(cx).focus.clone();
            cx.on_focus_in(&handle, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(&handle, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        window.focus(&url.read(cx).focus);
        cx.observe_window_activation(window, |_, _, cx| cx.notify())
            .detach();
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            let confirmed = this.confirmed;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |parent, cx| parent.define_closed(confirmed, cx));
            });
        })
        .detach();
        Self {
            owner,
            ownership: Some(Ownership::attach(window, parent)),
            name,
            url,
            focus,
            controls,
            remotes,
            fetch: true,
            loading: false,
            confirmed: false,
            validation_started: false,
            error: None,
            access_error: false,
            pending: None,
        }
    }

    fn fast_error(&self, cx: &App) -> Option<(Field, String)> {
        let name_text = self.name.read(cx).snapshot();
        let url_text = self.url.read(cx).snapshot();
        let name = name_text.trim();
        let url = url_text.trim();
        if name.is_empty() {
            Some((Field::Name, "Remote name cannot be empty".into()))
        } else if !valid_ref_name(name) {
            Some((
                Field::Name,
                "Remote name contains illegal characters".into(),
            ))
        } else if name != "origin" && self.remotes.iter().any(|remote| remote == name) {
            Some((Field::Name, format!("Remote name '{name}' is already used")))
        } else if url.is_empty() {
            Some((Field::Url, "Remote URL cannot be empty".into()))
        } else {
            None
        }
    }

    fn changed(&mut self, field: Field, cx: &mut Context<Self>) {
        if self.validation_started {
            let error = self.fast_error(cx);
            if error.is_some() || !self.access_error || field == Field::Url {
                self.error = error;
                self.access_error = false;
            }
        }
        cx.notify();
    }

    fn accept(&mut self, _: &Accept, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.validation_started = true;
        self.error = self.fast_error(cx);
        self.access_error = false;
        if let Some((field, _)) = &self.error {
            if std::env::var_os("RUSTGIT_PUSH_DIAGNOSTICS").is_some() {
                rustgit_client::diagnostic!("REMOTE state=invalid field={field:?}");
            }
            window.focus(
                &if *field == Field::Name {
                    &self.name
                } else {
                    &self.url
                }
                .read(cx)
                .focus,
            );
            cx.notify();
            return;
        }
        self.pending = Some((
            self.name.read(cx).text().trim().into(),
            self.url.read(cx).text().trim().into(),
        ));
        self.loading = true;
        window.focus(&self.focus);
        let url = self.pending.as_ref().unwrap().1.clone();
        let owner = self.owner.clone();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |parent, cx| {
                parent.queue_remote(Request::CheckRemote { url }, cx)
            });
        });
        cx.notify();
    }

    pub fn receive(
        &mut self,
        result: Result<Response, GitError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Response::RemoteChecked) if self.loading => {
                if std::env::var_os("RUSTGIT_PUSH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!("REMOTE state=checked");
                }
                self.confirmed = true;
                let (name, url) = self.pending.take().unwrap();
                let owner = self.owner.clone();
                let fetch = self.fetch;
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |parent, cx| parent.add_remote(name, url, fetch, cx));
                });
                window.remove_window();
            }
            Err(error) => {
                if std::env::var_os("RUSTGIT_PUSH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!("REMOTE state=access-failed");
                }
                self.loading = false;
                self.pending = None;
                self.access_error = true;
                self.error = Some((Field::Url, error.to_string()));
                window.focus(&self.url.read(cx).focus);
            }
            _ => {}
        }
        cx.notify();
    }

    fn traverse(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let handles = [
            self.name.read(cx).focus.clone(),
            self.url.read(cx).focus.clone(),
            self.controls[0].clone(),
            self.controls[1].clone(),
            self.controls[2].clone(),
        ];
        let current = handles
            .iter()
            .position(|handle| handle.is_focused(window))
            .unwrap_or(0);
        for step in 1..=5 {
            let index = (current as isize + step * delta).rem_euclid(5) as usize;
            if self.loading && index != 4
                || index == 3 && self.error.is_some() && !self.access_error
            {
                continue;
            }
            window.focus(&handles[index]);
            break;
        }
        cx.notify();
    }

    fn field(&self, field: Field, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let editor = if field == Field::Name {
            &self.name
        } else {
            &self.url
        };
        let error = self
            .error
            .as_ref()
            .filter(|(which, _)| *which == field)
            .map(|(_, text)| text.clone());
        div()
            .id(if field == Field::Name {
                "remote-name"
            } else {
                "remote-url"
            })
            .h(px(28.))
            .flex_1()
            .min_w_0()
            .border_1()
            .rounded(px(4.))
            .border_color(rgb(if error.is_some() {
                0xe64c65
            } else if !self.loading
                && window.is_window_active()
                && editor.read(cx).focus.is_focused(window)
            {
                0x3574f0
            } else {
                0x4e5157
            }))
            .px(px(8.))
            .py(px(3.))
            .flex()
            .items_center()
            .when(!self.loading, |d| d.child(editor.clone()))
            .when(self.loading, |d| {
                d.child(
                    div()
                        .flex_1()
                        .opacity(0.5)
                        .child(editor.read(cx).text_owned()),
                )
                .when(field == Field::Url, |d| {
                    d.child(icon("refresh").opacity(0.5))
                })
            })
            .when_some(error, |d, error| {
                d.tooltip(move |_, cx| cx.new(|_| ValidationHint(error.clone().into())).into())
            })
            .into_any_element()
    }
}

struct ValidationHint(SharedString);
impl Render for ValidationHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(400.))
            .p(px(8.))
            .bg(rgb(0x402929))
            .border_1()
            .border_color(rgb(0xa63a3a))
            .rounded(px(4.))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .child(self.0.clone())
    }
}

impl Render for DefineRemote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = !self.loading && (self.error.is_none() || self.access_error);
        div()
            .id("define-remote")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(20.))
            .track_focus(&self.focus)
            .key_context("RemoteDialog")
            .on_action(cx.listener(Self::accept))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &NextField, window, cx| this.traverse(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousField, window, cx| this.traverse(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Activate, window, cx| {
                if this.controls[0].is_focused(window) {
                    this.fetch = !this.fetch;
                    cx.notify();
                } else if this.controls[1].is_focused(window) {
                    this.accept(&Accept, window, cx);
                } else if this.controls[2].is_focused(window) {
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .h(px(40.))
                    .flex_shrink_0()
                    .pl(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon("app-logo"))
                    .child("Define Remote")
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("close-remote")
                            .occlude()
                            .w(px(32.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|d| d.bg(rgb(0xc42b1c)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(icon("close"))
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(16.))
                    .pt(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .child(div().w(px(46.)).flex_shrink_0().child("Name:"))
                            .child(self.field(Field::Name, window, cx)),
                    )
                    .child(
                        div()
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .child(div().w(px(46.)).flex_shrink_0().child("URL:"))
                            .child(self.field(Field::Url, window, cx)),
                    )
                    .child(
                        div()
                            .id("fetch-remote")
                            .h(px(16.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .track_focus(&self.controls[0])
                            .key_context("RemoteControl")
                            .child(checkbox(self.fetch))
                            .child("Fetch remote")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.fetch = !this.fetch;
                                window.focus(&this.controls[0]);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .h(px(47.))
                    .flex_shrink_0()
                    .px(px(15.))
                    .pb(px(11.))
                    .flex()
                    .items_end()
                    .justify_end()
                    .gap(px(12.))
                    .child(
                        button("OK")
                            .w(px(72.))
                            .px_0()
                            .track_focus(&self.controls[1])
                            .key_context("RemoteControl")
                            .when(enabled, |d| {
                                d.bg(rgb(0x3574f0))
                                    .border_color(rgb(0x3574f0))
                                    .text_color(rgb(0xffffff))
                            })
                            .when(!enabled, |d| {
                                d.text_color(rgb(0x5a5d63))
                                    .border_color(rgb(0x393b40))
                                    .hover(|d| d.bg(rgb(PANEL)))
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.accept(&Accept, window, cx)),
                            ),
                    )
                    .child(
                        button("Cancel")
                            .w(px(72.))
                            .px_0()
                            .track_focus(&self.controls[2])
                            .key_context("RemoteControl")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
    }
}
