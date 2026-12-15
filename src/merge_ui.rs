use crate::{
    modal::Ownership,
    ui::{Client, button},
    worker::Request,
};
use gpui::{prelude::*, *};
use std::path::PathBuf;

actions!(merge_dialog, [Accept, Cancel, Next]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("MergeExcluded")),
        KeyBinding::new("enter", Accept, Some("MergeExcluded")),
        KeyBinding::new("space", Accept, Some("MergeExcluded")),
        KeyBinding::new("tab", Next, Some("MergeExcluded")),
        KeyBinding::new("shift-tab", Next, Some("MergeExcluded")),
    ]);
}

pub struct MergeExcluded {
    ownership: Option<Ownership>,
    owner: WeakEntity<Client>,
    focus: FocusHandle,
    controls: [FocusHandle; 2],
    excluded: Vec<PathBuf>,
    scroll: UniformListScrollHandle,
    retry: Option<Box<Request>>,
    approved: bool,
}

impl MergeExcluded {
    pub fn new(
        owner: WeakEntity<Client>,
        excluded: Vec<PathBuf>,
        retry: Box<Request>,
        parent: isize,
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
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            let retry = if this.approved {
                this.retry.take()
            } else {
                None
            };
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| client.merge_confirmation_closed(retry, cx));
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            focus: cx.focus_handle(),
            controls,
            excluded,
            scroll: UniformListScrollHandle::new(),
            retry: Some(retry),
            approved: false,
        }
    }

    fn accept(&mut self, _: &Accept, window: &mut Window, _: &mut Context<Self>) {
        self.approved = !self.controls[1].is_focused(window);
        window.remove_window();
    }
}

impl Render for MergeExcluded {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("merge-excluded")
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
            .key_context("MergeExcluded")
            .on_action(cx.listener(Self::accept))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, window, _| {
                let next = usize::from(this.controls[0].is_focused(window));
                window.focus(&this.controls[next]);
            }))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .child("Changes Excluded from Merge Commit"),
            )
            .child("Are you sure you want to exclude these changed files from merge commit?")
            .child(crate::scrollbar::list_view(
                uniform_list(
                    "excluded-files",
                    self.excluded.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|index| {
                                div()
                                    .h(px(24.))
                                    .px(px(8.))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(this.excluded[index].to_string_lossy().into_owned())
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .border_1()
                .border_color(rgb(0x40434a)),
                &self.scroll,
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("Commit Anyway")
                            .bg(rgb(0x2f5eb9))
                            .track_focus(&self.controls[0])
                            .on_click(cx.listener(|this, _, window, _| {
                                this.approved = true;
                                window.remove_window();
                            })),
                    )
                    .child(
                        button("Cancel")
                            .track_focus(&self.controls[1])
                            .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                    ),
            )
    }
}
