use crate::{
    modal::{Ownership, native_handle},
    ui::{Client, button, icon},
};
use gpui::{prelude::*, *};
use rustgit_client::progress::{Listener, Presentation, Snapshot};
use std::{sync::Arc, time::Duration};

actions!(task_progress, [Close, Cancel]);
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some("TaskProgress")),
        KeyBinding::new("enter", Cancel, Some("TaskProgressCancel")),
        KeyBinding::new("space", Cancel, Some("TaskProgressCancel")),
    ]);
}

pub struct Progress {
    owner: WindowHandle<Client>,
    listener: Arc<Listener>,
    snapshot: Option<Snapshot>,
    visible: bool,
    delay: Option<Task<()>>,
    animation: Option<Task<()>>,
    details: Option<WindowHandle<Details>>,
    modal: Option<WindowHandle<Details>>,
}
impl Progress {
    pub fn new(listener: Listener, owner: WindowHandle<Client>, cx: &mut Context<Self>) -> Self {
        let listener = Arc::new(listener);
        let receiver = listener.clone();
        cx.spawn(async move |this, cx| {
            while receiver.recv().await.is_ok() {
                // Sample the newest state. Git output never queues individual UI updates.
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let snapshot = receiver.snapshot();
                if this
                    .update(cx, |this, cx| this.receive(snapshot, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            owner,
            listener,
            snapshot: None,
            visible: false,
            delay: None,
            animation: None,
            details: None,
            modal: None,
        }
    }

    pub fn blocks_close(&self) -> bool {
        self.modal.is_some()
    }

    pub fn finish(&mut self, id: u64, cx: &mut Context<Self>) {
        if self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.id == id)
        {
            self.receive(None, cx);
        }
    }

    fn receive(&mut self, snapshot: Option<Snapshot>, cx: &mut Context<Self>) {
        let previous = self.snapshot.as_ref().map(|snapshot| snapshot.id);
        let next = snapshot.as_ref().map(|snapshot| snapshot.id);
        self.snapshot = snapshot;
        if previous != next {
            self.delay.take();
            self.close_windows(cx);
            self.visible = false;
            if let Some(snapshot) = &self.snapshot {
                let id = snapshot.id;
                let remaining =
                    Duration::from_millis(300).saturating_sub(snapshot.started.elapsed());
                let timer = cx.background_executor().timer(remaining);
                self.delay = Some(cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |this, cx| {
                        // A completion can arrive before the next sampled notification.
                        let current = this.listener.snapshot();
                        if current.as_ref().is_some_and(|snapshot| snapshot.id == id) {
                            this.snapshot = current;
                            this.visible = true;
                            this.animate(cx);
                            if this.snapshot.as_ref().is_some_and(|snapshot| {
                                snapshot.presentation == Presentation::Modal
                            }) {
                                this.open_details(true, None, cx);
                            }
                            this.diagnostics("visible");
                            cx.notify();
                        }
                    });
                }));
            }
        }
        self.animate(cx);
        if self.visible || previous != next {
            self.diagnostics("update");
            cx.notify();
        }
    }

    fn animate(&mut self, cx: &mut Context<Self>) {
        let needed = self.visible
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.fraction.is_none());
        if !needed {
            self.animation.take();
            return;
        }
        if self.animation.is_some() {
            return;
        }
        self.animation = Some(cx.spawn(async move |this, cx| {
            loop {
                // DarculaProgressBarUI repaints every 50 ms, independently of monitor refresh.
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        let needed = this.visible
                            && this
                                .snapshot
                                .as_ref()
                                .is_some_and(|snapshot| snapshot.fraction.is_none());
                        if needed {
                            cx.notify();
                        } else {
                            this.animation.take();
                        }
                        needed
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn diagnostics(&self, event: &str) {
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            if let Some(snapshot) = &self.snapshot {
                rustgit_client::diagnostic!(
                    "PROGRESS event={event} id={} title={:?} fraction={:?} details={:?} visible={} cancellable={} stopping={} mode={:?} elapsed_ms={}",
                    snapshot.id,
                    snapshot.title,
                    snapshot.fraction,
                    snapshot.details,
                    self.visible,
                    snapshot.cancellable,
                    snapshot.stopping,
                    snapshot.presentation,
                    snapshot.started.elapsed().as_millis()
                );
            } else {
                rustgit_client::diagnostic!("PROGRESS event={event} idle=true");
            }
        }
    }

    fn close_windows(&mut self, cx: &mut Context<Self>) {
        for handle in [self.details.take(), self.modal.take()]
            .into_iter()
            .flatten()
        {
            let _ = handle.update(cx, |this, window, _| {
                this.ownership.take();
                window.remove_window();
            });
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(snapshot) = &mut self.snapshot
            && !snapshot.stopping
            && self.listener.cancel(snapshot.id)
        {
            snapshot.stopping = true;
            self.diagnostics("cancel");
            cx.notify();
        }
    }

    fn open_details(
        &mut self,
        modal: bool,
        parent: Option<(isize, Bounds<Pixels>)>,
        cx: &mut Context<Self>,
    ) {
        if self.details.is_some() || self.modal.is_some() {
            return;
        }
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let owner = self.owner;
        let progress = cx.entity();
        let initial = snapshot.clone();
        let title = if modal {
            snapshot.title.to_string()
        } else {
            "Background Tasks".into()
        };
        let dimensions = if modal {
            size(px(if snapshot.cancellable { 560. } else { 478. }), px(146.))
        } else {
            size(px(460.), px(150.))
        };
        let parent = parent.or_else(|| {
            owner
                .update(cx, |_, window, _| (native_handle(window), window.bounds()))
                .ok()
        });
        let Some((native, bounds)) = parent else {
            return;
        };
        let origin = if modal {
            bounds.center() - point(dimensions.width / 2., dimensions.height / 2.)
        } else {
            bounds.bottom_right() - point(dimensions.width + px(12.), dimensions.height + px(34.))
        };
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, dimensions))),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_minimizable: false,
                is_resizable: false,
                kind: if modal {
                    WindowKind::Normal
                } else {
                    WindowKind::PopUp
                },
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Details::new(progress, initial, modal, native, window, cx)),
        ) {
            Ok(handle) => {
                if modal {
                    self.modal = Some(handle);
                } else {
                    self.details = Some(handle);
                }
            }
            Err(error) => log::warn!("Cannot open task progress: {error}"),
        }
    }
}

impl Render for Progress {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snapshot) = self.snapshot.as_ref().filter(|_| self.visible) else {
            return div().into_any_element();
        };
        if snapshot.presentation == Presentation::Modal {
            return div().into_any_element();
        }
        div()
            .id("task-progress")
            .h(px(24.))
            .w(px(300.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(4.))
            .rounded(px(3.))
            .hover(|view| view.bg(rgb(0x303236)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(if snapshot.stopping {
                        "Stopping…".into()
                    } else {
                        snapshot.text.to_string()
                    }),
            )
            .child(div().w(px(100.)).child(bar(snapshot)))
            .when(snapshot.cancellable, |view| {
                view.child(
                    div()
                        .id("cancel-task")
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(if snapshot.stopping { 0.4 } else { 1. })
                        .child(icon("close").size(px(12.)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.cancel(cx);
                        })),
                )
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_details(false, Some((native_handle(window), window.bounds())), cx)
            }))
            .into_any_element()
    }
}

fn bar(snapshot: &Snapshot) -> AnyElement {
    let frame = (snapshot.started.elapsed().as_millis() / 50 % 16) as f32;
    div()
        .relative()
        .h(px(4.))
        .w_full()
        .rounded(px(2.))
        .overflow_hidden()
        .bg(rgb(0x43454a))
        .child(if let Some(fraction) = snapshot.fraction {
            div()
                .h_full()
                .w(relative(fraction.clamp(0., 1.)))
                .bg(rgb(0x467ff2))
                .rounded(px(2.))
                .into_any_element()
        } else {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    // Rebased uses a cyclic GradientPaint with 6 px steps and 16 frames.
                    for index in 0..(f32::from(bounds.size.width) / 96.).ceil() as usize + 3 {
                        let left = frame * 12. - 192. + index as f32 * 96.;
                        let colors = if index % 2 == 0 {
                            [0x6b9bfa, 0x366ace]
                        } else {
                            [0x366ace, 0x6b9bfa]
                        };
                        window.paint_quad(fill(
                            Bounds::new(
                                point(bounds.left() + px(left), bounds.top()),
                                size(px(96.), bounds.size.height),
                            ),
                            linear_gradient(
                                90.,
                                linear_color_stop(rgb(colors[0]), 0.),
                                linear_color_stop(rgb(colors[1]), 1.),
                            ),
                        ));
                    }
                },
            )
            .size_full()
            .into_any_element()
        })
        .into_any_element()
}

struct Details {
    progress: Entity<Progress>,
    snapshot: Option<Snapshot>,
    modal: bool,
    ownership: Option<Ownership>,
    focus: FocusHandle,
}
impl Details {
    fn new(
        progress: Entity<Progress>,
        initial: Snapshot,
        modal: bool,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        cx.observe(&progress, |this, progress, cx| {
            this.snapshot = progress.read(cx).snapshot.clone();
            cx.notify();
        })
        .detach();
        let close = progress.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if modal {
                let _ = close.update(cx, |this, cx| this.cancel(cx));
                false
            } else {
                true
            }
        });
        let released = progress.downgrade();
        let handle = window
            .window_handle()
            .downcast::<Details>()
            .expect("the task progress window");
        cx.on_release(move |_, cx| {
            cx.defer(move |cx| {
                let _ = released.update(cx, |this, cx| {
                    let current = if modal {
                        &mut this.modal
                    } else {
                        &mut this.details
                    };
                    if *current == Some(handle) {
                        *current = None;
                    }
                    cx.notify();
                });
            })
        })
        .detach();
        Self {
            progress,
            snapshot: Some(initial),
            modal,
            ownership: Some(if modal {
                Ownership::attach(window, parent)
            } else {
                Ownership::popup(window, parent)
            }),
            focus,
        }
    }
}
impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.snapshot.clone();
        let Some(snapshot) = snapshot else {
            return div().into_any_element();
        };
        div()
            .relative()
            .size_full()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .bg(rgb(0x26282c))
            .text_color(rgb(0xbcbec4))
            .font_family("Inter")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("TaskProgress")
            .on_action(cx.listener(|this, _: &Close, window, cx| {
                if this.modal {
                    this.progress.update(cx, |this, cx| this.cancel(cx));
                } else {
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                this.progress.update(cx, |this, cx| this.cancel(cx))
            }))
            .when(self.modal, |view| view.child(crate::modal::drag_region()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if self.modal {
                                snapshot.title.to_string()
                            } else {
                                "Background Tasks".into()
                            }),
                    )
                    .when(!self.modal, |view| {
                        view.child(
                            div()
                                .id("close-background-tasks")
                                .child(icon("close"))
                                .on_click(|_, window, _| window.remove_window()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(div().text_ellipsis().child(if snapshot.stopping {
                                "Stopping…".into()
                            } else {
                                snapshot.text.to_string()
                            }))
                            .child(bar(&snapshot))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0x6f737a))
                                    .text_ellipsis()
                                    .child(snapshot.details.to_string()),
                            ),
                    )
                    .when(snapshot.cancellable, |view| {
                        view.child(
                            button("Cancel")
                                .track_focus(&self.focus)
                                .key_context("TaskProgressCancel")
                                .opacity(if snapshot.stopping { 0.4 } else { 1. })
                                .on_click(cx.listener(|this, event, _, cx| {
                                    if matches!(event, ClickEvent::Mouse(_)) {
                                        this.progress.update(cx, |this, cx| this.cancel(cx));
                                    }
                                })),
                        )
                    }),
            )
            .into_any_element()
    }
}
