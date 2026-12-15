use super::*;
use crate::modal::{Ownership, native_handle};
use rustgit_client::{
    branch_compare::{FileChange, Plan},
    branch_get::Prepared,
};

actions!(comparison_get, [Accept, Cancel, Next]);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("ComparisonGet")),
        KeyBinding::new("space", Accept, Some("ComparisonGet")),
        KeyBinding::new("escape", Cancel, Some("ComparisonGet")),
        KeyBinding::new("tab", Next, Some("ComparisonGet")),
        KeyBinding::new("shift-tab", Next, Some("ComparisonGet")),
    ]);
}

impl Client {
    pub(super) fn start_comparison_get(
        &mut self,
        plan: Arc<Plan>,
        changes: Vec<FileChange>,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.comparison_get_window.is_some() || changes.is_empty() {
            return;
        }
        let owner = window
            .window_handle()
            .downcast::<Client>()
            .expect("the main client window");
        let parent = native_handle(window);
        let title = format!("Get from Branch '{}'", plan.branch.name);
        let bounds = Bounds::new(
            window.bounds().center() - point(px(270.), px(105.)),
            size(px(540.), px(210.)),
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.clone().into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(440.), px(185.))),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| GetDialog::new(owner, restore_focus, parent, title, window, cx))
            },
        ) {
            Ok(dialog) => {
                self.comparison_get_window = Some(dialog);
                self.submit_comparison_get(Request::PrepareComparisonGet(plan, changes), cx);
            }
            Err(error) => {
                self.report_push_error(format!("Cannot open Get from Branch: {error}"), cx)
            }
        }
    }

    fn submit_comparison_get(&mut self, request: Request, cx: &mut Context<Self>) {
        let epoch = self.epoch;
        self.request(request, cx);
        if self.epoch == epoch
            && let Some(dialog) = self.comparison_get_window
        {
            let _ = dialog.update(cx, |dialog, window, cx| {
                dialog.fail("The Git worker is busy. Try again.".into(), window, cx)
            });
        }
    }

    pub(super) fn accept_comparison_get(&mut self, event: Event, cx: &mut Context<Self>) {
        let Some(dialog) = self.comparison_get_window else {
            return;
        };
        match event.result {
            Ok(Response::ComparisonGetPrepared(prepared)) => {
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!(
                        "COMPARISON_GET prepared modified={}",
                        prepared.modified().len()
                    );
                }
                if let Ok(Some(prepared)) = dialog.update(cx, |dialog, window, cx| {
                    dialog.prepared(prepared, window, cx)
                }) {
                    self.submit_comparison_get(Request::ApplyComparisonGet(prepared, false), cx);
                }
            }
            Ok(Response::ComparisonGetFinished(comparison, error)) => {
                if let Some(comparison) = comparison
                    && let Some(view) = &self.comparison
                {
                    view.update(cx, |view, cx| view.after_get(comparison, cx));
                }
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!("COMPARISON_GET finished error={error:?}");
                }
                if let Some(error) = error {
                    let _ = dialog.update(cx, |dialog, window, cx| dialog.fail(error, window, cx));
                } else {
                    let _ = dialog.update(cx, |_, window, _| window.remove_window());
                    self.status.clear();
                }
                self.request(Request::Status, cx);
            }
            Err(error) => {
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!("COMPARISON_GET failed error={error:?}");
                }
                let _ = dialog.update(cx, |dialog, window, cx| {
                    dialog.fail(error.to_string(), window, cx)
                });
                self.request(Request::Status, cx);
            }
            _ => {}
        }
        self.flush_watch(cx);
        cx.notify();
    }
}

enum State {
    Loading,
    Confirm,
    Error,
}

pub(super) struct GetDialog {
    ownership: Option<Ownership>,
    owner: WindowHandle<Client>,
    restore_focus: FocusHandle,
    controls: [FocusHandle; 2],
    focus: FocusHandle,
    title: String,
    message: String,
    message_scroll: ScrollHandle,
    state: State,
    prepared: Option<Box<Prepared>>,
}

impl GetDialog {
    fn new(
        owner: WindowHandle<Client>,
        restore_focus: FocusHandle,
        parent: isize,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls = [cx.focus_handle(), cx.focus_handle()];
        window.focus(&controls[0]);
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.upgrade()
                .is_none_or(|view| !matches!(view.read(cx).state, State::Loading))
        });
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner;
            let focus = this.restore_focus.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, window, cx| {
                    client.comparison_get_window = None;
                    window.activate_window();
                    window.focus(&focus);
                    cx.notify();
                    if client.watch_diagnostics {
                        rustgit_client::diagnostic!("COMPARISON_GET closed");
                    }
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            restore_focus,
            controls,
            focus: cx.focus_handle(),
            title,
            message: "Searching for Modified Files…".into(),
            message_scroll: ScrollHandle::new(),
            state: State::Loading,
            prepared: None,
        }
    }
    fn prepared(
        &mut self,
        prepared: Box<Prepared>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Box<Prepared>> {
        if prepared.modified().is_empty() {
            self.message = "Loading Content from Branch…".into();
            cx.notify();
            return Some(prepared);
        }
        self.message = if prepared.modified().len() == 1 {
            let path = prepared.modified()[0].to_string_lossy();
            let path = path.strip_prefix("\\\\?\\").unwrap_or(&path);
            let path = compact_path(
                path,
                prepared.modified()[0]
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .chars()
                    .count(),
                40,
            );
            format!("File {path} has been locally modified.")
        } else {
            "Some files were locally modified.".into()
        };
        self.state = State::Confirm;
        self.prepared = Some(prepared);
        window.focus(&self.controls[0]);
        cx.notify();
        None
    }
    fn fail(&mut self, error: String, window: &mut Window, cx: &mut Context<Self>) {
        self.state = State::Error;
        self.prepared = None;
        self.title = "Cannot Copy Changes".into();
        window.set_window_title(&self.title);
        self.message = error;
        window.focus(&self.controls[0]);
        cx.notify();
    }
    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.state, State::Error) {
            window.remove_window();
            return;
        }
        if !matches!(self.state, State::Confirm) {
            return;
        }
        if self.controls[1].is_focused(window) {
            window.remove_window();
            return;
        }
        let Some(prepared) = self.prepared.take() else {
            return;
        };
        self.state = State::Loading;
        self.message = "Loading Content from Branch…".into();
        cx.notify();
        let _ = self.owner.update(cx, |client, _, cx| {
            client.submit_comparison_get(Request::ApplyComparisonGet(prepared, true), cx)
        });
    }
}

impl Render for GetDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let confirm = matches!(self.state, State::Confirm);
        let loading = matches!(self.state, State::Loading);
        let plural = self
            .prepared
            .as_ref()
            .is_some_and(|prepared| prepared.modified().len() > 1);
        div()
            .size_full()
            .relative()
            .child(crate::modal::drag_region())
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .p(px(20.))
            .pt(px(20.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .key_context("ComparisonGet")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Accept, window, cx| this.accept(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, _| {
                if !matches!(this.state, State::Loading) {
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(|this, _: &Next, window, _| {
                if matches!(this.state, State::Confirm) {
                    let index = usize::from(this.controls[0].is_focused(window));
                    window.focus(&this.controls[index]);
                }
            }))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .text_ellipsis()
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .gap(px(14.))
                    .flex_1()
                    .min_h_0()
                    .child(
                        img(ImageSource::Resource(Resource::Embedded(
                            if matches!(self.state, State::Error) {
                                "error-dialog"
                            } else {
                                "warning-dialog"
                            }
                            .into(),
                        )))
                        .size(px(28.))
                        .opacity(if loading { 0. } else { 1. }),
                    )
                    .child(
                        crate::scrollbar::viewport(
                            div()
                                .id("comparison-get-message")
                                .size_full()
                                .overflow_y_scroll()
                                .whitespace_normal()
                                .child(self.message.clone()),
                            &self.message_scroll,
                            "comparison-get-scrollbar",
                            Axis::Vertical,
                        )
                        .flex_1(),
                    ),
            )
            .when(!loading, |view| {
                view.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            button(if confirm {
                                if plural {
                                    "Overwrite Modified Files"
                                } else {
                                    "Overwrite Modified File"
                                }
                            } else {
                                "OK"
                            })
                            .bg(rgb(0x2f5eb9))
                            .track_focus(&self.controls[0])
                            .on_click(cx.listener(|this, _, window, cx| this.accept(window, cx))),
                        )
                        .when(confirm, |view| {
                            view.child(
                                button("Cancel").track_focus(&self.controls[1]).on_click(
                                    cx.listener(|_, _, window, _| window.remove_window()),
                                ),
                            )
                        }),
                )
            })
    }
}

fn compact_path(path: &str, name_length: usize, count: usize) -> String {
    let characters: Vec<_> = path.chars().collect();
    if characters.len() <= count {
        return path.to_owned();
    }
    if count <= name_length {
        return characters[characters.len() - count..].iter().collect();
    }
    let dots = 3.min(count - name_length);
    let shown = count - dots;
    let left = (shown - name_length).div_ceil(2);
    let right = shown - left;
    characters[..left]
        .iter()
        .chain(std::iter::repeat_n(&'.', dots))
        .chain(characters[characters.len() - right..].iter())
        .collect()
}
