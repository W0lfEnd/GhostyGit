use super::*;
use crate::search_widgets::{self, SearchOption};
use crate::ui::{button, tool};
use rustgit_client::{
    git::DIFF_LIMIT,
    text_search::{Matcher, Options},
};

actions!(
    file_find,
    [Find, Replace, NextMatch, PreviousMatch, CloseFind]
);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Find, Some("FileEditor")),
        KeyBinding::new("ctrl-r", Replace, Some("FileEditor")),
        KeyBinding::new("f3", NextMatch, Some("FileFind")),
        KeyBinding::new("shift-f3", PreviousMatch, Some("FileFind")),
        KeyBinding::new("shift-enter", PreviousMatch, Some("FileFind")),
        KeyBinding::new("escape", CloseFind, Some("FileFind")),
    ]);
}

pub(super) struct State {
    query: Entity<Editor>,
    replacement: Entity<Editor>,
    replacing: bool,
    options: Options,
    preserve_case: bool,
    only_selection: bool,
    initial_selection: Range<usize>,
    excluded: std::collections::HashSet<Range<usize>>,
    query_revision: u64,
    document_revision: Option<u64>,
    matcher: Option<Matcher>,
    matches: Rc<[Range<usize>]>,
    error: Option<&'static str>,
}

impl State {
    fn includes(&self, range: &Range<usize>) -> bool {
        (!self.only_selection
            || (self.initial_selection.start <= range.start
                && self.initial_selection.end >= range.end))
            && !self.excluded.contains(range)
    }
}

impl Editor {
    fn show_find(&mut self, replacing: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let query = self
                .text()
                .get(self.selection.clone())
                .filter(|s| !s.contains('\n') && s.len() <= 4096)
                .unwrap_or_default()
                .to_owned();
            let field = cx.new(|cx| {
                let mut field = Editor::new("Find", false, cx);
                field.set_text(query, true, cx);
                field
            });
            let replacement = cx.new(|cx| Editor::new("Replace", false, cx));
            cx.observe(&field, |this, field, cx| {
                if this
                    .find
                    .as_ref()
                    .is_some_and(|state| state.query_revision != field.read(cx).revision())
                {
                    this.update_find(cx);
                } else {
                    cx.notify();
                }
            })
            .detach();
            cx.observe(&replacement, |_, _, cx| cx.notify()).detach();
            cx.subscribe(&field, |this, _, _: &Submitted, cx| {
                this.step_find(false, cx)
            })
            .detach();
            cx.subscribe(&replacement, |this, _, _: &Submitted, cx| {
                this.replace_found(false, cx)
            })
            .detach();
            self.find = Some(State {
                query: field,
                replacement,
                replacing,
                options: Options::default(),
                only_selection: false,
                preserve_case: false,
                initial_selection: self.selection.clone(),
                excluded: Default::default(),
                query_revision: u64::MAX,
                document_revision: None,
                matcher: None,
                matches: Rc::from([]),
                error: None,
            });
            self.update_find(cx);
        }
        let state = self.find.as_mut().expect("find bar");
        state.replacing = replacing && !self.read_only;
        state.query.update(cx, |field, cx| {
            let end = field.text().len();
            field.select_range(0..end, cx);
            window.focus(&field.focus);
        });
        cx.notify();
    }

    fn update_find(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.find.as_mut() else {
            return;
        };
        let field = state.query.read(cx);
        state.query_revision = field.revision();
        let matcher = state.options.compile(&field.text());
        state.error = matcher.as_ref().err().copied();
        state.matcher = matcher.ok().flatten();
        state.document_revision = None;
        state.excluded.clear();
        let state = self.find.as_ref().unwrap();
        let range = state.matcher.as_ref().and_then(|matcher| {
            let text = self.text();
            let mut ranges = matcher.ranges(&text).filter(|range| state.includes(range));
            let first = ranges.next()?;
            if first.start >= self.selection.start {
                Some(first)
            } else {
                ranges
                    .find(|range| range.start >= self.selection.start)
                    .or(Some(first))
            }
        });
        if let Some(range) = range {
            self.select_range(range, cx);
        }
        cx.notify();
    }

    fn step_find(&mut self, previous: bool, cx: &mut Context<Self>) {
        let Some(state) = self.find.as_ref() else {
            return;
        };
        if state.document_revision == Some(self.revision()) && state.matches.len() <= 10_000 {
            let matches = &state.matches;
            let range = if previous {
                let end = matches.partition_point(|range| range.end <= self.selection.start);
                matches[..end]
                    .iter()
                    .rev()
                    .find(|range| **range != self.selection)
                    .or_else(|| matches.last())
            } else {
                let start = matches.partition_point(|range| range.start < self.selection.end);
                matches[start..]
                    .iter()
                    .find(|range| **range != self.selection)
                    .or_else(|| matches.first())
            };
            if let Some(range) = range.cloned() {
                self.select_range(range, cx);
            }
            return;
        }
        let range = state.matcher.as_ref().and_then(|matcher| {
            let text = self.text();
            let mut ranges = matcher.ranges(&text).filter(|range| state.includes(range));
            let first = ranges.next()?;
            if previous {
                let mut before = None;
                let mut last = first.clone();
                for range in std::iter::once(first).chain(ranges) {
                    if range.end <= self.selection.start && range != self.selection {
                        before = Some(range.clone());
                    } else if before.is_some() {
                        break;
                    }
                    last = range;
                }
                before.or(Some(last))
            } else if first.start >= self.selection.end && first != self.selection {
                Some(first)
            } else {
                ranges
                    .find(|range| range.start >= self.selection.end && *range != self.selection)
                    .or(Some(first))
            }
        });
        if let Some(range) = range {
            self.select_range(range, cx);
        }
    }

    fn replace_found(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(state) = self
            .find
            .as_ref()
            .filter(|state| state.replacing && !self.read_only)
        else {
            return;
        };
        let Some(matcher) = state.matcher.clone() else {
            return;
        };
        let matcher = matcher.with_preserve_case(state.preserve_case);
        let replacement = state.replacement.read(cx).text_owned();
        if all {
            let (len, replacement) = {
                let text = self.text();
                if state.matches.is_empty() {
                    return;
                }
                (
                    text.len(),
                    matcher.replace_ranges(
                        &text,
                        matcher.ranges(&text).filter(|range| state.includes(range)),
                        &replacement,
                        DIFF_LIMIT,
                    ),
                )
            };
            let Some(replacement) = replacement else {
                self.replace_error(cx);
                return;
            };
            if self.replace(0..len, &replacement, cx) {
                self.find.as_mut().unwrap().error = None;
            }
        } else {
            let replacement = {
                let text = self.text();
                let range = if state.includes(&self.selection)
                    && matcher.matches_at(&text, &self.selection)
                {
                    self.selection.clone()
                } else {
                    let mut ranges = matcher.ranges(&text).filter(|range| state.includes(range));
                    let Some(first) = ranges.next() else {
                        return;
                    };
                    if first.start >= self.selection.start {
                        first
                    } else {
                        ranges
                            .find(|range| range.start >= self.selection.start)
                            .unwrap_or(first)
                    }
                };
                matcher
                    .replacement(&text, &range, &replacement, DIFF_LIMIT)
                    .map(|value| (range, value))
            };
            let Some((range, value)) = replacement else {
                self.replace_error(cx);
                return;
            };
            if self.replace(range, &value, cx) {
                self.find.as_mut().unwrap().error = None;
                self.step_find(false, cx);
            }
        }
    }

    fn replace_error(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.find {
            state.error = Some("Invalid replacement or size limit");
            cx.notify();
        }
    }

    pub(super) fn map_file_find(&mut self, change: &Change) {
        let Some(state) = &mut self.find else {
            return;
        };
        if self.document.1.is_some() || change.reload {
            state.excluded.clear();
            state.initial_selection = 0..0;
            state.only_selection = false;
            return;
        }
        let document = self.document.0.state.borrow();
        let map = |range: Range<usize>| {
            let anchor = range.start;
            change
                .map_selection(&Selection::new(range, anchor), document.text())
                .range
        };
        if !state.initial_selection.is_empty() {
            state.initial_selection = map(state.initial_selection.clone());
        }
        if !state.excluded.is_empty() {
            state.excluded = state
                .excluded
                .drain()
                .filter(|range| range.end <= change.range.start || range.start >= change.range.end)
                .map(map)
                .collect();
        }
    }

    pub(crate) fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if self.text().get(range.clone()).is_some() {
            if self.bounds.is_none() {
                let row = self.visual_row(self.row_for_offset(range.end));
                self.scroll_after_layout(-self.line_height() * row as f32, cx);
            }
            self.anchor = range.start;
            self.move_to(range.end, true, cx);
        }
    }

    pub(crate) fn replace_search_matches(
        &mut self,
        edit: &rustgit_client::project_search::Edit,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), rustgit_client::git::GitError> {
        use rustgit_client::git::GitError;
        if self.read_only {
            return Err(GitError("The editor is read-only.".into()));
        }
        let (len, value) = {
            let text = self.text();
            let value = edit.apply(&text, replacement)?;
            if value == *text {
                return Ok(());
            }
            (text.len(), value)
        };
        if !self.replace(0..len, &value, cx) {
            return Err(GitError(
                "The replacement exceeds the file editor limit.".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn file_find_view(
        &mut self,
        content: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.is_file {
            return content;
        }
        let revision = self.revision();
        if let Some(state) = self
            .find
            .as_mut()
            .filter(|state| state.document_revision != Some(revision))
        {
            let matches = state
                .matcher
                .as_ref()
                .map(|matcher| {
                    let document = self.document.0.state.borrow();
                    let text = self
                        .document
                        .range_in(&document)
                        .ok()
                        .and_then(|range| document.text().get(range))
                        .unwrap_or_default();
                    matcher
                        .ranges(text)
                        .filter(|range| state.includes(range))
                        .take(10_001)
                        .collect::<Rc<[_]>>()
                })
                .unwrap_or_default();
            if self.diagnostics {
                rustgit_client::diagnostic!("FILE_SEARCH matches={}", matches.len());
            }
            state.matches = matches;
            state.document_revision = Some(revision);
        }

        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .key_context("FileEditor")
            .on_action(cx.listener(|this, _: &Find, window, cx| this.show_find(false, window, cx)))
            .on_action(
                cx.listener(|this, _: &Replace, window, cx| this.show_find(true, window, cx)),
            )
            .when_some(self.find.as_ref(), |view, state| {
                view.key_context("FileEditor FileFind")
                    .on_action(cx.listener(|this, _: &NextMatch, _, cx| this.step_find(false, cx)))
                    .on_action(
                        cx.listener(|this, _: &PreviousMatch, _, cx| this.step_find(true, cx)),
                    )
                    .on_action(cx.listener(|this, _: &CloseFind, window, cx| {
                        this.find = None;
                        window.focus(&this.focus);
                        cx.notify();
                    }))
                    .child(self.find_bar(state, window, cx))
            })
            .child(div().flex_1().min_h_0().min_w_0().child(content))
            .into_any_element()
    }

    pub(super) fn find_highlights(&self) -> Option<Rc<[Range<usize>]>> {
        self.find.as_ref().map(|state| state.matches.clone())
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        window.focus(&self.focus);
        cx.notify();
    }

    fn find_bar(&self, state: &State, window: &Window, cx: &mut Context<Self>) -> Div {
        let total = state.matches.len();
        let count = if let Some(error) = state.error {
            error.to_owned()
        } else if state.matcher.is_none() {
            String::new()
        } else if total == 0 {
            "0 results".into()
        } else if total > 10_000 {
            "10,000+ results".into()
        } else {
            let index = state
                .matches
                .partition_point(|range| range.start < self.selection.start);
            let current = state
                .matches
                .get(index)
                .filter(|range| **range == self.selection)
                .map_or(0, |_| index + 1);
            format!("{current}/{total}")
        };
        let can_replace = !self.read_only && total > 0;
        let query_tools = div()
            .when(!state.query.read(cx).text().is_empty(), |view| {
                view.child(
                    tool("close", "Clear search")
                        .size(px(21.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(state) = &this.find {
                                state.query.update(cx, |field, cx| {
                                    field.set_text(String::new(), false, cx);
                                    window.focus(&field.focus);
                                });
                            }
                        })),
                )
            })
            .child(search_widgets::multiline_tool(
                state.query.clone(),
                cx,
                "Multiline search",
            ))
            .children(SearchOption::ALL.map(|option| {
                option
                    .view(state.options)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(state) = &mut this.find {
                            option.toggle(&mut state.options);
                        }
                        this.update_find(cx);
                    }))
            }));
        let replacement_tools =
            div()
                .when(!state.replacement.read(cx).text().is_empty(), |view| {
                    view.child(tool("close", "Clear replacement").size(px(21.)).on_click(
                        cx.listener(|this, _, window, cx| {
                            if let Some(state) = &this.find {
                                state.replacement.update(cx, |field, cx| {
                                    field.set_text(String::new(), false, cx);
                                    window.focus(&field.focus);
                                });
                                cx.notify();
                            }
                        }),
                    ))
                })
                .child(search_widgets::multiline_tool(
                    state.replacement.clone(),
                    cx,
                    "Multiline replacement",
                ))
                .child(
                    search_widgets::toggle(
                        "Aᴀ",
                        "Preserve case",
                        state.preserve_case && !state.options.regex,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(state) = &mut this.find {
                            state.preserve_case = !state.preserve_case;
                            cx.notify();
                        }
                    })),
                );
        let query = search_widgets::field(
            state.query.clone(),
            query_tools,
            26.,
            state.error.is_some(),
            window,
            cx,
        )
        .max_w(px(412.));
        let replacement = search_widgets::field(
            state.replacement.clone(),
            replacement_tools,
            24.,
            false,
            window,
            cx,
        )
        .max_w(px(412.));
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w_0()
            .gap(px(4.))
            .px(px(6.))
            .py(px(6.))
            .text_size(px(13.))
            .font_family("Inter")
            .bg(rgb(0x202225))
            .border_b_1()
            .border_color(rgb(0x26282c))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(5.))
                    .child(
                        tool(
                            if state.replacing { "down" } else { "right" },
                            "Toggle Replace (Ctrl+R)",
                        )
                        .size(px(26.))
                        .when(self.read_only, |view| view.opacity(0.35))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(state) = &this.find
                                && !this.read_only
                            {
                                this.show_find(!state.replacing, window, cx);
                            }
                        })),
                    )
                    .child(query)
                    .child(
                        div()
                            .ml(px(7.))
                            .min_w(px(70.))
                            .text_center()
                            .text_size(px(12.))
                            .text_color(rgb(if state.error.is_some() {
                                0xef7770
                            } else {
                                0x858a92
                            }))
                            .child(count),
                    )
                    .child(
                        tool("up", "Previous match (Shift+F3)")
                            .size(px(22.))
                            .on_click(cx.listener(|this, _, _, cx| this.step_find(true, cx))),
                    )
                    .child(
                        tool("down", "Next match (F3)")
                            .size(px(22.))
                            .on_click(cx.listener(|this, _, _, cx| this.step_find(false, cx))),
                    )
                    .child(
                        tool("search-filter", "Search in selection")
                            .size(px(22.))
                            .when(state.only_selection, |view| view.bg(rgb(0x2e436e)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(state) = &mut this.find
                                    && !state.initial_selection.is_empty()
                                {
                                    state.only_selection = !state.only_selection;
                                    this.update_find(cx);
                                }
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        tool("close", "Close Find (Esc)").size(px(22.)).on_click(
                            cx.listener(|this, _, window, cx| this.close_find(window, cx)),
                        ),
                    ),
            )
            .when(state.replacing && !self.read_only, |view| {
                view.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .pl(px(31.))
                        .child(replacement)
                        .child(
                            button("Replace")
                                .h(px(22.))
                                .when(!can_replace, |view| view.opacity(0.4))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.replace_found(false, cx)),
                                ),
                        )
                        .child(
                            button("Replace All")
                                .h(px(22.))
                                .when(!can_replace, |view| view.opacity(0.4))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.replace_found(true, cx)),
                                ),
                        )
                        .child(
                            button("Exclude")
                                .h(px(22.))
                                .when(!can_replace, |view| view.opacity(0.4))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(state) = &mut this.find
                                        && state.matches.contains(&this.selection)
                                    {
                                        state.excluded.insert(this.selection.clone());
                                        state.document_revision = None;
                                        this.step_find(false, cx);
                                        cx.notify();
                                    }
                                })),
                        ),
                )
            })
    }
}
