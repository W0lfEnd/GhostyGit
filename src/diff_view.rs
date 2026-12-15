use crate::input::FILE_FONT;
use crate::scrollbar::{ChangeStripes, Scrollbars};
use crate::ui::image_preview_ui;
use gpui::{prelude::*, *};
use rustgit_client::diff::{
    CHANGED_LINE_COLOR, Document, INLINE_DELETE_COLOR, INLINE_INSERT_COLOR, OneSided, RowKind,
    SourceLine, inline_changes, word_changes,
};
use rustgit_client::keywords::{COLOR as KEYWORD_COLOR, Language};
use rustgit_client::working_diff::{Edits, Preview};
use std::{collections::HashMap, ops::Range, path::Path};
use unicode_segmentation::UnicodeSegmentation;

const STYLED_ROWS_BYTES: usize = 256 * 1024;

struct StyledLine {
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

struct StyledRow {
    sides: [Option<StyledLine>; 2],
    bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct TextPoint {
    row: usize,
    byte: usize,
}

#[derive(Clone, Copy)]
struct Selection {
    left: bool,
    anchor: TextPoint,
    head: TextPoint,
}

impl Selection {
    fn ordered(self) -> (TextPoint, TextPoint) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    fn bytes_at(self, row: usize, len: usize) -> Option<Range<usize>> {
        let (start, end) = self.ordered();
        if row < start.row || row > end.row {
            return None;
        }
        let low = if row == start.row { start.byte } else { 0 };
        let high = if row == end.row { end.byte } else { len };
        Some(low.min(len)..high.min(len))
    }
}

pub struct DiffView {
    document: Document,
    title: SharedString,
    language: Option<Language>,
    scroll: UniformListScrollHandle,
    horizontal: [ScrollHandle; 2],
    content_width: [Pixels; 2],
    focus: FocusHandle,
    selection: Option<Selection>,
    selecting: bool,
    line_anchor: Option<TextPoint>,
    scrollbars: Scrollbars,
    stripes: ChangeStripes,
    images: image_preview_ui::State,
    difference: usize,
    side_titles: Option<[SharedString; 2]>,
    edits: Option<Edits>,
    styled_rows: HashMap<usize, StyledRow>,
    empty_message: &'static str,
}

pub struct ApplyBlock {
    pub index: usize,
    pub append: bool,
}
impl EventEmitter<ApplyBlock> for DiffView {}

impl DiffView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.images.clear(cx)).detach();
        Self {
            document: Document::default(),
            title: "".into(),
            language: None,
            scroll: UniformListScrollHandle::new(),
            horizontal: std::array::from_fn(|_| ScrollHandle::new()),
            content_width: [px(0.); 2],
            focus: cx.focus_handle(),
            selection: None,
            selecting: false,
            line_anchor: None,
            scrollbars: Scrollbars::default(),
            stripes: ChangeStripes::default(),
            images: image_preview_ui::State::default(),
            difference: 0,
            side_titles: None,
            edits: None,
            styled_rows: HashMap::new(),
            empty_message: "Contents are identical",
        }
    }
    pub fn set_document(
        &mut self,
        document: Document,
        title: SharedString,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        self.scrollbars.clear_drag();
        for scroll in &self.horizontal {
            scroll.set_offset(point(px(0.), px(0.)));
        }
        self.replace_document(document, cx);
        self.title = title;
        self.language = Language::for_path(path);
        self.side_titles = None;
        self.edits = None;
        self.empty_message = "Contents are identical";
        self.difference = 0;
        self.scroll.scroll_to_item(
            self.document.changes.first().copied().unwrap_or(0),
            ScrollStrategy::Center,
        );
        cx.notify();
    }
    pub fn set_working(&mut self, preview: Preview, title: SharedString, cx: &mut Context<Self>) {
        let keep_scroll = self.title == title && self.document.row_count() != 0;
        if keep_scroll {
            self.refresh_document(preview.document, cx);
        } else {
            let path = title.clone();
            self.set_document(preview.document, title, Path::new(path.as_ref()), cx);
        }
        self.edits = preview.edits;
    }

    pub fn working_path(&self) -> Option<&std::path::Path> {
        self.edits
            .as_ref()
            .map(|edits| edits.version.path.as_path())
    }

    pub fn apply_working(&self, action: &ApplyBlock) -> Option<rustgit_client::worker::Request> {
        let edits = self.edits.as_ref()?;
        let text = edits.apply(&self.document, action.index, action.append)?;
        Some(rustgit_client::worker::Request::ApplyWorkingBlock(
            edits.version.clone(),
            edits.head.clone(),
            text,
        ))
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.scrollbars.clear_drag();
        self.replace_document(Document::default(), cx);
        self.edits = None;
        self.empty_message = "Contents are identical";
        self.language = None;
        cx.notify();
    }

    pub fn show_empty_message(&mut self, message: &'static str, cx: &mut Context<Self>) {
        if self.document.row_count() == 0 {
            self.empty_message = message;
            cx.notify();
        }
    }
    pub fn refresh_document(&mut self, document: Document, cx: &mut Context<Self>) {
        let row = self
            .document
            .changes
            .get(self.difference)
            .copied()
            .unwrap_or(0);
        self.difference = document
            .changes
            .partition_point(|change| *change < row)
            .min(document.changes.len().saturating_sub(1));
        self.replace_document(document, cx);
        cx.notify();
    }
    fn replace_document(&mut self, mut document: Document, cx: &mut Context<Self>) {
        self.styled_rows = HashMap::new();
        self.selection = None;
        self.stop_selecting();
        let mut widths = [0; 2];
        let mut spans: Vec<(RowKind, Range<usize>)> = Vec::new();
        for (index, row) in document.rows().enumerate() {
            for (max, line) in widths.iter_mut().zip([&row.before, &row.after]) {
                if let Some(line) = line {
                    *max = (*max).max(document.line(line).len());
                }
            }
            if row.kind != RowKind::Context {
                if let Some((kind, span)) = spans.last_mut()
                    && *kind == row.kind
                    && span.end == index
                {
                    span.end += 1;
                } else {
                    spans.push((row.kind, index..index + 1));
                }
            }
        }
        self.content_width = widths.map(|width| px(84. + width as f32 * 8.));
        if let Some(images) = document.images.take() {
            self.images.prepare(
                images.repo,
                image_preview_ui::Target::Diff(images.sides),
                cx,
            );
        } else {
            self.images.clear(cx);
        }
        self.stripes = ChangeStripes::new(document.row_count(), spans.into_iter());
        self.document = document;
    }
    pub fn position(&self) -> (Point<Pixels>, usize) {
        (self.scroll.0.borrow().base_handle.offset(), self.difference)
    }

    pub fn restore_position(&mut self, (offset, difference): (Point<Pixels>, usize)) {
        let mut scroll = self.scroll.0.borrow_mut();
        scroll.deferred_scroll_to_item = None;
        scroll.base_handle.set_offset(offset);
        self.difference = difference.min(self.document.changes.len().saturating_sub(1));
    }

    pub fn park_text(&mut self, cx: &mut Context<Self>) -> Option<(Point<Pixels>, usize)> {
        let bytes = self.document.content_bytes();
        if bytes <= 128 * 1024 {
            return None;
        }
        let position = self.position();
        self.clear(cx);
        Some(position)
    }

    pub fn suspend(&mut self, cx: &mut App) {
        self.scrollbars.clear_drag();
        self.images.suspend(cx);
        if !self.styled_rows.is_empty() {
            self.styled_rows = HashMap::new();
        }
    }

    fn styled_row(&self, index: usize) -> StyledRow {
        let row = self.document.row(index);
        let [before, after] = match (&row.before, &row.after) {
            (Some(before), Some(after)) if row.kind == RowKind::Changed => {
                let compare = if self.edits.is_some() {
                    word_changes
                } else {
                    inline_changes
                };
                compare(self.document.line(before), self.document.line(after))
            }
            _ => [Vec::new(), Vec::new()],
        };
        let sides = [
            (row.before.as_ref(), before, INLINE_DELETE_COLOR),
            (row.after.as_ref(), after, INLINE_INSERT_COLOR),
        ]
        .map(|(source, spans, color)| {
            source.map(|source| {
                let text = self.document.line(source);
                StyledLine {
                    text: SharedString::from(text.to_owned()),
                    highlights: inline_styles(
                        syntax_highlights(text, self.language),
                        &spans,
                        color,
                    ),
                }
            })
        });
        let bytes = sides
            .iter()
            .flatten()
            .map(|line| {
                line.text.len()
                    + line.highlights.capacity()
                        * std::mem::size_of::<(Range<usize>, HighlightStyle)>()
            })
            .sum();
        StyledRow { sides, bytes }
    }

    fn retain_cached_rows(&mut self, rows: &Range<usize>) -> usize {
        let nearby = rows.start.saturating_sub(16)..rows.end.saturating_add(16);
        self.styled_rows.retain(|index, _| nearby.contains(index));
        self.styled_rows.values().map(|row| row.bytes).sum()
    }
    pub fn set_side_titles(&mut self, titles: [SharedString; 2], cx: &mut Context<Self>) {
        self.side_titles = Some(titles);
        cx.notify();
    }
    pub fn navigate(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.document.changes.is_empty() {
            return;
        }
        self.difference = self
            .difference
            .saturating_add_signed(delta)
            .min(self.document.changes.len() - 1);
        self.scroll.scroll_to_item(
            self.document.changes[self.difference],
            ScrollStrategy::Center,
        );
        cx.notify();
    }
    fn copy_selection(&self, cx: &mut Context<Self>) {
        let Some(selection) = self
            .selection
            .filter(|selection| selection.anchor != selection.head)
        else {
            return;
        };
        let (start, end) = selection.ordered();
        let mut text = String::new();
        let mut first = true;
        for row in start.row..=end.row {
            let item = self.document.row(row);
            if let Some(source) = if selection.left {
                &item.before
            } else {
                &item.after
            } {
                let line = self.document.line(source);
                if let Some(bytes) = selection.bytes_at(row, line.len()) {
                    if !first {
                        text.push('\n');
                    }
                    first = false;
                    text.push_str(&line[bytes]);
                }
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.document.row_count().checked_sub(1) else {
            return;
        };
        self.selection = Some(Selection {
            left: self.selection.map_or(
                self.document.one_sided == Some(OneSided::Removed),
                |value| value.left,
            ),
            anchor: TextPoint { row: 0, byte: 0 },
            head: TextPoint {
                row,
                byte: usize::MAX,
            },
        });
        cx.notify();
    }

    fn stop_selecting(&mut self) {
        self.selecting = false;
        self.line_anchor = None;
    }

    fn side(
        &self,
        row: (usize, Option<&SourceLine>, RowKind),
        left: bool,
        styled: Option<&StyledLine>,
        action: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (index, line, kind) = row;
        let side = usize::from(!left);
        let color = match kind {
            RowKind::Context => 0x191a1c,
            RowKind::Changed => CHANGED_LINE_COLOR,
            RowKind::Added => {
                if left {
                    0x191a1c
                } else {
                    INLINE_INSERT_COLOR
                }
            }
            RowKind::Removed => {
                if left {
                    if self.edits.is_some() || self.document.one_sided.is_some() {
                        0x484a4a
                    } else {
                        0x443033
                    }
                } else {
                    0x191a1c
                }
            }
        };
        let single = self.document.one_sided.is_some();
        let gutter = div()
            .w(px(52.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(if single { color } else { 0x1e2023 }))
            .text_color(rgb(0x73767c))
            .px(px(4.))
            .flex()
            .items_center()
            .when(left && !single, |d| d.justify_end())
            .child(div().child(line.map_or_else(String::new, |l| l.number().to_string())))
            .when(left && self.edits.is_some(), |d| {
                d.child(div().size(px(18.)).children(action))
            });
        let code = div()
            .id(if left { "before-code" } else { "after-code" })
            .flex_1()
            .w_0()
            .h_full()
            .overflow_hidden()
            .relative()
            .whitespace_nowrap()
            .when_some(styled, |d, styled| {
                let text = StyledText::new(styled.text.clone())
                    .with_highlights(styled.highlights.iter().cloned());
                let layout = text.layout().clone();
                let drag_layout = layout.clone();
                let drag_text = styled.text.clone();
                let paint_layout = layout.clone();
                let len = styled.text.len();
                let word_text = styled.text.clone();
                let selected = self
                    .selection
                    .filter(|selection| selection.left == left)
                    .and_then(|selection| selection.bytes_at(index, len))
                    .filter(|range| !range.is_empty());
                d.cursor(CursorStyle::IBeam)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            let mut byte = layout
                                .index_for_position(event.position)
                                .unwrap_or_else(|byte| byte)
                                .min(len);
                            while !word_text.is_char_boundary(byte) {
                                byte -= 1;
                            }
                            let position = TextPoint { row: index, byte };
                            let mut selection = this
                                .selection
                                .filter(|value| event.modifiers.shift && value.left == left)
                                .unwrap_or(Selection {
                                    left,
                                    anchor: position,
                                    head: position,
                                });
                            selection.head = position;
                            this.line_anchor = None;
                            if !event.modifiers.shift && event.click_count >= 3 {
                                selection.anchor = TextPoint {
                                    row: index,
                                    byte: 0,
                                };
                                selection.head.byte = len;
                                this.line_anchor = Some(selection.head);
                            } else if !event.modifiers.shift
                                && event.click_count == 2
                                && let Some((start, word)) =
                                    word_text.split_word_bound_indices().find(|(start, word)| {
                                        *start <= byte && byte < *start + word.len()
                                    })
                            {
                                selection.anchor = TextPoint {
                                    row: index,
                                    byte: start,
                                };
                                selection.head.byte = start + word.len();
                            }
                            this.selecting = true;
                            this.selection = Some(selection);
                            window.focus(&this.focus);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        if this.selecting
                            && event.pressed_button == Some(MouseButton::Left)
                            && let Some(selection) = &mut this.selection
                            && selection.left == left
                        {
                            let mut byte = drag_layout
                                .index_for_position(event.position)
                                .unwrap_or_else(|byte| byte)
                                .min(len);
                            while !drag_text.is_char_boundary(byte) {
                                byte -= 1;
                            }
                            let (anchor, next) = if let Some(anchor) = this.line_anchor {
                                if index < anchor.row {
                                    (
                                        anchor,
                                        TextPoint {
                                            row: index,
                                            byte: 0,
                                        },
                                    )
                                } else {
                                    (
                                        TextPoint {
                                            row: anchor.row,
                                            byte: 0,
                                        },
                                        TextPoint {
                                            row: index,
                                            byte: len,
                                        },
                                    )
                                }
                            } else {
                                (selection.anchor, TextPoint { row: index, byte })
                            };
                            if anchor != selection.anchor || next != selection.head {
                                selection.anchor = anchor;
                                selection.head = next;
                                cx.notify();
                            }
                        }
                    }))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(16.) + self.horizontal[side].offset().x)
                            .h_full()
                            .w(self.content_width[side])
                            .child(text)
                            .when_some(selected, |view, range| {
                                view.child(
                                    canvas(
                                        |_, _, _| (),
                                        move |bounds, (), window, _| {
                                            if let (Some(start), Some(end)) = (
                                                paint_layout.position_for_index(range.start),
                                                paint_layout.position_for_index(range.end),
                                            ) {
                                                window.paint_quad(fill(
                                                    Bounds::new(
                                                        point(start.x.min(end.x), bounds.top()),
                                                        size((end.x - start.x).abs(), px(22.)),
                                                    ),
                                                    rgba(0x40669f75),
                                                ));
                                            }
                                        },
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                            }),
                    )
            });
        let row = div()
            .flex_1()
            .w_0()
            .h_full()
            .flex()
            .items_center()
            .bg(rgb(color));
        if left && !single {
            row.child(code).child(gutter).into_any_element()
        } else {
            row.child(gutter).child(code).into_any_element()
        }
    }

    fn horizontal_bar(&self, side: usize) -> Div {
        let id = if side == 0 {
            "diff-before-scroll"
        } else {
            "diff-after-scroll"
        };
        div()
            .absolute()
            .bottom_0()
            .h(px(8.))
            .w(relative(if self.document.one_sided.is_some() {
                1.
            } else {
                0.5
            }))
            .when(side == 0, |view| view.left_0())
            .when(side == 1, |view| view.right_0())
            .child(
                crate::scrollbar::viewport(
                    div()
                        .id(id)
                        .size_full()
                        .overflow_x_scroll()
                        .child(div().h_full().w(self.content_width[side]).flex_shrink_0()),
                    &self.horizontal[side],
                    id,
                    Axis::Horizontal,
                )
                .size_full(),
            )
    }

    fn revision_title(&self, side: usize) -> impl IntoElement {
        div()
            .flex_1()
            .w_0()
            .px(px(8.))
            .overflow_hidden()
            .text_ellipsis()
            .child(self.side_titles.as_ref().map_or_else(
                || {
                    format!(
                        "{} ({})",
                        self.title,
                        if side == 0 { "Before" } else { "After" }
                    )
                },
                |titles| titles[side].to_string(),
            ))
    }
}

pub(crate) fn one_sided_notice(side: OneSided) -> Div {
    div()
        .h(px(26.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .px(px(10.))
        .gap(px(6.))
        .bg(rgb(0x233558))
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .bg(rgb(0x548af7))
                .text_color(rgb(0x191a1c))
                .child("i"),
        )
        .child(side.message())
}

impl Render for DiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.images.active() {
            return self
                .images
                .content(self.side_titles.as_ref(), |view| &mut view.images, cx);
        }
        let count = self.document.changes.len();
        let one_sided = self.document.one_sided;
        div()
            .id("diff-view")
            .flex_1()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .key_context("Editor")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &crate::input::Copy, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &crate::input::SelectAll, _, cx| this.select_all(cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.stop_selecting()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.stop_selecting()),
            )
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .bg(rgb(0x212326))
                    .child(
                        crate::ui::tool("up", "Previous Difference (Shift+F7)")
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(-1, cx))),
                    )
                    .child(
                        crate::ui::tool("down", "Next Difference (F7)")
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(1, cx))),
                    )
                    .child(div().flex_1())
                    .child(format!(
                        "{count} {}",
                        if count == 1 {
                            "difference"
                        } else {
                            "differences"
                        }
                    ))
                    .child(div().w(px(16.))),
            )
            .child(
                div()
                    .h(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .border_b_1()
                    .border_color(rgb(0x33353b))
                    .text_size(px(12.))
                    .when(one_sided != Some(OneSided::Added), |d| {
                        d.child(self.revision_title(0))
                    })
                    .when(one_sided != Some(OneSided::Removed), |d| {
                        d.child(self.revision_title(1))
                    }),
            )
            .when_some(one_sided.filter(|_| self.document.binary), |d, side| {
                d.child(one_sided_notice(side))
            })
            .when(self.document.truncated, |d| {
                d.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(rgb(0xd7ab75))
                        .child("The preview reached its size limit."),
                )
            })
            .when(self.document.binary, |d| {
                d.child(
                    div().flex_1().flex().items_center().justify_center().child(
                        if self.document.one_sided.is_some() {
                            "Binary content"
                        } else if self
                            .document
                            .patch
                            .starts_with("Binary files are identical")
                        {
                            "Binary files are identical"
                        } else {
                            "Binary files are different"
                        },
                    ),
                )
            })
            .when(
                !self.document.binary && self.document.row_count() == 0 && one_sided.is_none(),
                |d| {
                    d.child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(self.empty_message),
                    )
                },
            )
            .when(self.document.row_count() != 0, |d| {
                let rows = uniform_list(
                    "side-by-side-diff",
                    self.document.row_count(),
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        let mut cached_bytes = this.retain_cached_rows(&range);
                        range
                            .map(|index| {
                                let mut uncached = None;
                                if !this.styled_rows.contains_key(&index) {
                                    let styled = this.styled_row(index);
                                    if cached_bytes + styled.bytes <= STYLED_ROWS_BYTES {
                                        cached_bytes += styled.bytes;
                                        this.styled_rows.insert(index, styled);
                                    } else {
                                        uncached = Some(styled);
                                    }
                                }
                                let row = this.document.row(index);
                                let styled = uncached
                                    .as_ref()
                                    .or_else(|| this.styled_rows.get(&index))
                                    .expect("styled diff row");
                                let kind = row.kind;
                                let action = this
                                    .edits
                                    .as_ref()
                                    .and_then(|_| this.document.changes.binary_search(&index).ok())
                                    .map(|hunk| {
                                        let append =
                                            window.modifiers().control && kind == RowKind::Changed;
                                        crate::ui::tool(
                                            if append { "diff-append" } else { "diff-accept" },
                                            if append { "Append" } else { "Revert" },
                                        )
                                        .size(px(18.))
                                        .on_click(cx.listener(
                                            move |_, event: &ClickEvent, _, cx| {
                                                cx.emit(ApplyBlock {
                                                    index: hunk,
                                                    append: event.modifiers().control
                                                        && kind == RowKind::Changed,
                                                });
                                                cx.stop_propagation();
                                            },
                                        ))
                                        .into_any_element()
                                    });
                                div()
                                    .id(("aligned-line", index))
                                    .w_full()
                                    .h(px(22.))
                                    .flex()
                                    .font_family(FILE_FONT)
                                    .text_size(px(13.))
                                    .line_height(px(22.))
                                    .text_color(rgb(0xbcbec4))
                                    .when(one_sided != Some(OneSided::Added), |d| {
                                        d.child(this.side(
                                            (index, row.before.as_ref(), row.kind),
                                            true,
                                            styled.sides[0].as_ref(),
                                            action,
                                            cx,
                                        ))
                                    })
                                    .when(one_sided.is_none(), |d| {
                                        d.child(
                                            div()
                                                .w(px(1.))
                                                .h_full()
                                                .flex_shrink_0()
                                                .bg(rgb(0x33353b)),
                                        )
                                    })
                                    .when(one_sided != Some(OneSided::Removed), |d| {
                                        d.child(this.side(
                                            (index, row.after.as_ref(), row.kind),
                                            false,
                                            styled.sides[1].as_ref(),
                                            None,
                                            cx,
                                        ))
                                    })
                            })
                            .collect()
                    }),
                )
                .track_scroll(self.scroll.clone())
                .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                    let delta = event.delta.pixel_delta(px(22.));
                    let dx = if delta.x != px(0.) {
                        delta.x
                    } else if event.modifiers.shift {
                        delta.y
                    } else {
                        return;
                    };
                    let bounds = this.scroll.0.borrow().base_handle.bounds();
                    let side = match this.document.one_sided {
                        Some(OneSided::Removed) => 0,
                        Some(OneSided::Added) => 1,
                        None => usize::from(event.position.x >= bounds.center().x),
                    };
                    let scroll = &this.horizontal[side];
                    if scroll.max_offset().width > px(0.) {
                        scroll.set_offset(point(
                            (scroll.offset().x + dx).clamp(-scroll.max_offset().width, px(0.)),
                            px(0.),
                        ));
                        cx.stop_propagation();
                        window.refresh();
                    }
                }))
                .size_full();
                d.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(rows)
                        .when(one_sided != Some(OneSided::Added), |view| {
                            view.child(self.horizontal_bar(0))
                        })
                        .when(one_sided != Some(OneSided::Removed), |view| {
                            view.child(self.horizontal_bar(1))
                        })
                        .child(self.scrollbars.pixels(
                            self.scroll.0.borrow().base_handle.clone(),
                            false,
                            &self.stripes,
                        )),
                )
            })
            .into_any_element()
    }
}

fn inline_styles(
    syntax: Vec<(Range<usize>, HighlightStyle)>,
    changes: &[Range<usize>],
    color: u32,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if changes.is_empty() {
        return syntax;
    }
    let mut boundaries = Vec::with_capacity(2 * (syntax.len() + changes.len()));
    for range in syntax.iter().map(|(range, _)| range).chain(changes) {
        boundaries.extend([range.start, range.end]);
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut syntax = syntax.into_iter().peekable();
    let mut changes = changes.iter().peekable();
    boundaries
        .windows(2)
        .filter_map(|points| {
            let start = points[0];
            while syntax.peek().is_some_and(|(range, _)| range.end <= start) {
                syntax.next();
            }
            while changes.peek().is_some_and(|range| range.end <= start) {
                changes.next();
            }
            let style = syntax
                .peek()
                .filter(|(range, _)| range.contains(&start))
                .map(|(_, style)| *style);
            let changed = changes.peek().is_some_and(|range| range.contains(&start));
            if style.is_none() && !changed {
                return None;
            }
            let mut style = style.unwrap_or_default();
            if changed {
                style.background_color = Some(rgb(color).into());
            }
            Some((start..points[1], style))
        })
        .collect()
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn historical_diff_selects_text_and_scrolls_long_lines(cx: &mut TestAppContext) {
        cx.update(crate::input::bind_keys);
        let window = cx.add_window(|_, cx| DiffView::new(cx));
        let line = "wide ".repeat(800);
        let patch = format!(
            "--- a/wide.txt\n+++ b/wide.txt\n@@ -1,2 +1,2 @@\n-old alpha\n+new alpha\n {line}\n"
        );
        window
            .update(cx, |view, _, cx| {
                view.set_document(
                    Document::parse(patch, false),
                    "wide.txt".into(),
                    Path::new("wide.txt"),
                    cx,
                );
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let bounds = window
            .update(cx, |view, _, _| {
                assert!(view.horizontal[0].max_offset().width > px(0.));
                assert!(view.horizontal[1].max_offset().width > px(0.));
                view.scroll.0.borrow().base_handle.bounds()
            })
            .unwrap();
        let left = point(bounds.left() + px(28.), bounds.top() + px(11.));
        visual.simulate_click(left, Modifiers::default());
        visual.dispatch_action(crate::input::SelectAll);
        visual.dispatch_action(crate::input::Copy);
        let text = visual.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(text.as_deref(), Some(format!("old alpha\n{line}").as_str()));
        let first = point(bounds.left() + px(17.), bounds.top() + px(11.));
        let second = first + point(px(50.), px(22.));
        visual.simulate_mouse_move(first, None, Modifiers::default());
        visual.simulate_mouse_down(first, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(second, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_up(second, MouseButton::Left, Modifiers::default());
        visual.dispatch_action(crate::input::Copy);
        let text = visual
            .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .unwrap();
        assert!(text.starts_with("old alpha\nwide"));
        assert!(text.len() < line.len());
        visual.simulate_event(MouseDownEvent {
            position: first,
            button: MouseButton::Left,
            click_count: 3,
            ..Default::default()
        });
        visual.simulate_mouse_move(
            first + point(px(2.), px(0.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.dispatch_action(crate::input::Copy);
        let text = visual.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(text.as_deref(), Some("old alpha"));
        visual.simulate_mouse_move(second, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_up(second, MouseButton::Left, Modifiers::default());
        visual.dispatch_action(crate::input::Copy);
        let text = visual.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(text.as_deref(), Some(format!("old alpha\n{line}").as_str()));
        visual.simulate_event(ScrollWheelEvent {
            position: left,
            delta: ScrollDelta::Pixels(point(px(-200.), px(0.))),
            ..Default::default()
        });
        window
            .update(cx, |view, _, _| {
                assert!(view.horizontal[0].offset().x < px(0.));
                assert_eq!(view.horizontal[1].offset().x, px(0.));
            })
            .unwrap();
    }
}

fn syntax_highlights(
    text: &str,
    language: Option<Language>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(language) = language else {
        return Vec::new();
    };
    let keyword = HighlightStyle {
        color: Some(rgb(KEYWORD_COLOR).into()),
        ..Default::default()
    };
    language
        .ranges(text)
        .map(|range| (range, keyword))
        .collect()
}
