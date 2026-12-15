use crate::{
    input::Editor,
    ui::{Hint, icon},
};
use gpui::{prelude::*, *};
use rustgit_client::text_search::Options;

#[derive(Clone, Copy)]
pub(crate) enum SearchOption {
    MatchCase,
    WholeWords,
    Regex,
}

impl SearchOption {
    pub(crate) const ALL: [Self; 3] = [Self::MatchCase, Self::WholeWords, Self::Regex];

    pub(crate) fn toggle(self, options: &mut Options) {
        let value = match self {
            Self::MatchCase => &mut options.match_case,
            Self::WholeWords => &mut options.whole_words,
            Self::Regex => &mut options.regex,
        };
        *value = !*value;
    }

    pub(crate) fn view(self, options: Options) -> Stateful<Div> {
        let (label, tooltip, active) = match self {
            Self::MatchCase => ("Cc", "Match case", options.match_case),
            Self::WholeWords => ("W", "Words", options.whole_words && !options.regex),
            Self::Regex => (".*", "Regex", options.regex),
        };
        toggle(label, tooltip, active)
            .when(matches!(self, Self::WholeWords) && options.regex, |view| {
                view.opacity(0.4)
            })
    }
}

pub(crate) fn toggle(label: &'static str, tooltip: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(tooltip)
        .occlude()
        .size(px(23.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .text_size(px(13.))
        .when(active, |view| view.bg(rgb(0x2e436e)))
        .hover(|view| view.bg(rgb(0x34363a)))
        .child(label)
        .tooltip(move |_, cx| cx.new(|_| Hint(tooltip.into())).into())
}

pub(crate) fn field(
    editor: Entity<Editor>,
    tools: Div,
    height: f32,
    error: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let focused = editor.read(cx).focus.is_focused(window);
    let multiline = editor.read(cx).is_multiline();
    let height = if multiline { height + 38. } else { height };
    div()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .min_h(px(height))
        .pl(px(6.))
        .pr(px(3.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(if error {
            0xc75450
        } else if focused {
            0x3676ed
        } else {
            0x414349
        }))
        .bg(rgb(0x202225))
        .child(icon("search"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(if multiline { height - 6. } else { 20. }))
                .child(editor),
        )
        .child(tools.flex().items_center().flex_shrink_0())
}

pub(crate) fn multiline_tool(
    editor: Entity<Editor>,
    cx: &App,
    title: &'static str,
) -> Stateful<Div> {
    crate::ui::tool("search-multiline", title)
        .size(px(23.))
        .when(editor.read(cx).is_multiline(), |view| {
            view.bg(rgb(0x2e436e))
        })
        .on_click(move |_, window, cx| {
            editor.update(cx, |field, cx| {
                if !field.is_read_only() {
                    field.toggle_search_input_mode(cx);
                    window.focus(&field.focus);
                }
            });
        })
}
