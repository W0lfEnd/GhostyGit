use crate::editor_code::{back, get, put};
use crate::editor_document::{Error, Selection};
use std::ops::Range;

pub const SIZE: usize = 4;

pub fn block_selection(text: &str, range: Range<usize>) -> bool {
    !range.is_empty()
        && text[range]
            .bytes()
            .any(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

fn bytes(mut value: usize) -> usize {
    let mut n = 1;
    while value >= 128 {
        value >>= 7;
        n += 1;
    }
    n
}

#[derive(Clone, Debug)]
pub struct Indent {
    code: Vec<u8>,
    raw: String,
    first: usize,
    last: usize,
    end: usize,
    delta: isize,
    pub after: Selection,
}

struct Prefix<'a> {
    start: usize,
    old: &'a str,
    new: usize,
}
impl Prefix<'_> {
    fn kind(&self) -> usize {
        if self.old.bytes().all(|b| b == b' ') {
            0
        } else if self.old.bytes().all(|b| b == b'\t') {
            1
        } else {
            2
        }
    }
}

fn prefixes<'a>(
    text: &'a str,
    selection: &'a Selection,
    outdent: bool,
) -> impl Iterator<Item = Prefix<'a>> {
    let first = text[..selection.range.start]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let last = selection.range.end.saturating_sub(usize::from(
        !selection.range.is_empty()
            && selection.range.end > 0
            && text.as_bytes()[selection.range.end - 1] == b'\n',
    ));
    text[first..]
        .split('\n')
        .scan(first, move |start, line| {
            if *start > last {
                return None;
            }
            let line_start = *start;
            *start += line.len() + 1;
            Some((line_start, line))
        })
        .filter_map(move |(line_start, line)| {
            let mut count = line
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
            if count == line.len()
                && selection.caret >= line_start
                && selection.caret < line_start + line.len()
            {
                count = selection.caret - line_start;
            }
            let old = &line[..count];
            let width = old.bytes().fold(0, |width, b| {
                if b == b'\t' {
                    width + SIZE - width % SIZE
                } else {
                    width + 1
                }
            });
            let new = if outdent {
                width.saturating_sub(SIZE)
            } else {
                width + SIZE
            };
            if old.len() == new && old.bytes().all(|b| b == b' ') {
                None
            } else {
                Some(Prefix {
                    start: line_start,
                    old,
                    new,
                })
            }
        })
}

impl Indent {
    pub fn new(
        text: &str,
        selection: &Selection,
        outdent: bool,
        base: usize,
        document_len: usize,
        limit: usize,
    ) -> Result<Option<Self>, Error> {
        if base
            .checked_add(text.len())
            .is_none_or(|end| end > document_len)
            || text.get(selection.range.clone()).is_none()
            || !text.is_char_boundary(selection.caret)
            || selection.caret > text.len()
            || !text.is_char_boundary(selection.anchor)
            || selection.anchor > text.len()
        {
            return Err(Error::InvalidRange);
        }
        let mut delta = 0isize;
        let mut code_bytes = 0;
        let mut raw_bytes = 0;
        let mut previous = 0;
        let mut first = None;
        let mut last = 0;
        let mut end = 0;
        for prefix in prefixes(text, selection, outdent) {
            let start = base + prefix.start;
            code_bytes += bytes(start - previous)
                + bytes(prefix.old.len() * 4 + prefix.kind())
                + bytes(prefix.new);
            if prefix.kind() == 2 {
                raw_bytes += prefix.old.len();
            }
            delta += prefix.new as isize - prefix.old.len() as isize;
            first.get_or_insert(start);
            last = start;
            end = start + prefix.old.len();
            previous = start;
        }
        let Some(first) = first else { return Ok(None) };
        if document_len
            .checked_add_signed(delta)
            .is_none_or(|len| len > limit)
        {
            return Err(Error::Limit);
        }
        let mut result = Self {
            code: Vec::with_capacity(code_bytes),
            raw: String::with_capacity(raw_bytes),
            first,
            last,
            end,
            delta,
            after: selection.clone(),
        };
        previous = 0;
        for prefix in prefixes(text, selection, outdent) {
            let start = base + prefix.start;
            put(&mut result.code, start - previous);
            put(&mut result.code, prefix.old.len() * 4 + prefix.kind());
            put(&mut result.code, prefix.new);
            if prefix.kind() == 2 {
                result.raw.push_str(prefix.old);
            }
            previous = start;
        }
        let mut after = selection.clone();
        result.for_each(false, |range, inserted| {
            let start = range.start - base;
            let end = range.end - base;
            let map = |offset: usize, right: bool| {
                if offset < start || offset == start && !right {
                    offset
                } else if offset >= end {
                    offset - range.len() + inserted
                } else {
                    start + (offset - start).min(inserted)
                }
            };
            after.range = map(after.range.start, true)..map(after.range.end, false);
        });
        result.for_each_full(|range, inserted| {
            let start = range.start - base;
            let end = range.end - base;
            after.caret = if after.caret >= end {
                after.caret - range.len() + inserted
            } else if after.caret >= start {
                after.caret.min(start + inserted)
            } else {
                after.caret
            };
        });
        let extend = !selection.range.is_empty()
            && (selection.range.start == 0 || text.as_bytes()[selection.range.start - 1] == b'\n')
            && (selection.range.end == text.len()
                || selection.range.end == 0
                || text.as_bytes()[selection.range.end - 1] == b'\n');
        if extend {
            after.range.start = selection.range.start;
        }
        if selection.range.is_empty() {
            after.range = after.caret..after.caret;
        }
        after.anchor = if selection.anchor == selection.range.end {
            after.range.end
        } else {
            after.range.start
        };
        after.range = after.range.start + base..after.range.end + base;
        after.anchor += base;
        after.caret += base;
        result.after = after;
        Ok(Some(result))
    }

    pub fn delta(&self) -> isize {
        self.delta
    }
    pub fn heap_bytes(&self) -> usize {
        self.code.capacity() + self.raw.capacity() + std::mem::size_of::<Self>()
    }
    pub fn bounds(&self, inverse: bool) -> (Range<usize>, usize) {
        let original = self.first..self.end;
        let after_end = self.end.checked_add_signed(self.delta).unwrap();
        if inverse {
            (self.first..after_end, original.len())
        } else {
            (original, after_end - self.first)
        }
    }
    fn entries(&self, mut visit: impl FnMut(usize, usize, usize, usize)) {
        let mut cursor = 0;
        let mut start = 0;
        while cursor < self.code.len() {
            start += get(&self.code, &mut cursor);
            let tag = get(&self.code, &mut cursor);
            let new = get(&self.code, &mut cursor);
            visit(start, tag >> 2, new, tag & 3);
        }
    }
    fn for_each_full(&self, mut visit: impl FnMut(Range<usize>, usize)) {
        let mut shift = 0isize;
        self.entries(|start, old, new, _| {
            let position = start.checked_add_signed(shift).unwrap();
            visit(position..position + old, new);
            shift += new as isize - old as isize;
        });
    }
    pub fn for_each(&self, inverse: bool, mut visit: impl FnMut(Range<usize>, usize)) {
        // DocumentImpl removes matching prefix and suffix bytes from change events.
        // Keep the full prefix in the journal for reconstruction and caret movement.
        let trim = |old: usize, new: usize, kind: usize, raw: &str| {
            let prefix = match kind {
                0 => old.min(new),
                1 => 0,
                _ => raw.bytes().take_while(|b| *b == b' ').count().min(new),
            };
            let suffix = if kind == 2 {
                raw.bytes()
                    .rev()
                    .take_while(|b| *b == b' ')
                    .count()
                    .min(old - prefix)
                    .min(new - prefix)
            } else {
                0
            };
            (prefix, suffix)
        };
        if inverse {
            let mut cursor = self.code.len();
            let mut start = self.last;
            let mut shift = self.delta;
            let mut raw = self.raw.len();
            while cursor > 0 {
                let new = back(&self.code, &mut cursor);
                let tag = back(&self.code, &mut cursor);
                let old = tag >> 2;
                let kind = tag & 3;
                let difference = back(&self.code, &mut cursor);
                let content = if kind == 2 {
                    raw -= old;
                    &self.raw[raw..raw + old]
                } else {
                    ""
                };
                let (prefix, suffix) = trim(old, new, kind, content);
                shift -= new as isize - old as isize;
                let position = start.checked_add_signed(shift).unwrap() + prefix;
                visit(
                    position..position + new - prefix - suffix,
                    old - prefix - suffix,
                );
                start = start.saturating_sub(difference);
            }
        } else {
            let mut shift = 0isize;
            let mut raw = 0;
            self.entries(|start, old, new, kind| {
                let content = if kind == 2 {
                    let content = &self.raw[raw..raw + old];
                    raw += old;
                    content
                } else {
                    ""
                };
                let (prefix, suffix) = trim(old, new, kind, content);
                let position = start.checked_add_signed(shift).unwrap() + prefix;
                visit(
                    position..position + old - prefix - suffix,
                    new - prefix - suffix,
                );
                shift += new as isize - old as isize;
            });
        }
    }
    pub fn apply(&self, text: &str, inverse: bool) -> String {
        let final_len = text
            .len()
            .checked_add_signed(if inverse { -self.delta } else { self.delta })
            .unwrap();
        let mut output = String::with_capacity(final_len);
        let mut cursor = 0;
        let mut raw = 0;
        let mut shift = 0isize;
        self.entries(|start, old, new, kind| {
            let position = if inverse {
                start.checked_add_signed(shift).unwrap()
            } else {
                start
            };
            output.push_str(&text[cursor..position]);
            if inverse {
                match kind {
                    0 => output.extend(std::iter::repeat_n(' ', old)),
                    1 => output.extend(std::iter::repeat_n('\t', old)),
                    _ => output.push_str(&self.raw[raw..raw + old]),
                }
            } else {
                output.extend(std::iter::repeat_n(' ', new));
            }
            if kind == 2 {
                raw += old;
            }
            cursor = position + if inverse { new } else { old };
            shift += new as isize - old as isize;
        });
        output.push_str(&text[cursor..]);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_document::{Command, Document};
    use serde::Deserialize;
    use std::collections::BTreeMap;
    #[derive(Deserialize)]
    struct State {
        text: String,
        caret: usize,
        start: usize,
        end: usize,
    }
    #[derive(Deserialize)]
    struct Case {
        initial: String,
        commands: Vec<String>,
        states: BTreeMap<String, State>,
    }
    fn check(doc: &Document, selection: &Selection, state: &State, label: &str) {
        assert_eq!(doc.text(), state.text, "{label}");
        assert_eq!(
            (selection.caret, selection.range.start, selection.range.end),
            (state.caret, state.start, state.end),
            "{label}"
        );
    }
    #[test]
    fn all_native_text_caret_and_selection_states_match() {
        let cases: BTreeMap<String, Case> =
            serde_json::from_str(include_str!("../tests/data/indent-oracle.json")).unwrap();
        assert_eq!(cases.len(), 32);
        for (name, case) in cases {
            let mut doc = Document::new(case.initial, 65536).unwrap();
            let mut selection = Selection::caret(doc.text().len());
            for command in case.commands {
                if let Some(offsets) = command.strip_prefix("S:") {
                    let offsets: Vec<_> = offsets
                        .split(',')
                        .map(|offset| {
                            if offset == "all" {
                                doc.text().encode_utf16().count()
                            } else {
                                offset.parse::<usize>().unwrap()
                            }
                        })
                        .collect();
                    let byte = |offset: usize| {
                        let mut units = 0;
                        doc.text()
                            .char_indices()
                            .find_map(|(i, c)| {
                                let here = units;
                                units += c.len_utf16();
                                (here == offset).then_some(i)
                            })
                            .unwrap_or(doc.text().len())
                    };
                    let start = byte(offsets[0]);
                    let end = byte(offsets[1]);
                    selection =
                        Selection::new(start.min(end)..start.max(end), start).with_caret(end);
                } else if command == "K:ShiftTab"
                    || block_selection(doc.text(), selection.range.clone())
                {
                    if let Some(change) = doc
                        .indent_view(
                            0..doc.text().len(),
                            selection.clone(),
                            command == "K:ShiftTab",
                        )
                        .unwrap()
                    {
                        selection = change.selection;
                    }
                } else {
                    let before = selection.range.start;
                    let start = doc.text()[..before].rfind('\n').map_or(0, |i| i + 1);
                    let col = doc.text()[start..before].chars().fold(0, |col, c| {
                        if c == '\t' {
                            col + SIZE - col % SIZE
                        } else {
                            col + 1
                        }
                    });
                    selection = doc
                        .replace_command(
                            selection.range.clone(),
                            " ".repeat(SIZE - col % SIZE),
                            selection,
                            Command::Tab,
                        )
                        .unwrap()
                        .selection;
                }
            }
            check(
                &doc,
                &selection,
                &case.states["after"],
                &format!("{name} after"),
            );
            let mut index = 0;
            while let Some(change) = doc.undo().unwrap() {
                index += 1;
                selection = change.selection;
                check(
                    &doc,
                    &selection,
                    &case.states[&format!("undo{index}")],
                    &format!("{name} undo{index}"),
                );
            }
            let mut index = 0;
            while let Some(change) = doc.redo().unwrap() {
                index += 1;
                selection = change.selection;
                check(
                    &doc,
                    &selection,
                    &case.states[&format!("redo{index}")],
                    &format!("{name} redo{index}"),
                );
            }
        }
    }
    #[test]
    fn compact_journal_replays_both_directions_and_nonzero_fragment_bases() {
        for (value, outdent) in [("x\n\tx\n \tx\n", false), ("    x\n\tx\n \tx", true)] {
            let selection = Selection::new(0..value.len(), 0);
            let source = format!("prefix|{value}|suffix");
            let indent = Indent::new(value, &selection, outdent, 7, source.len(), 65536)
                .unwrap()
                .unwrap();
            let after = indent.apply(&source, false);
            assert_eq!(indent.apply(&after, true), source);
            let mut replay = source.clone();
            indent.for_each(false, |range, inserted| {
                replay.replace_range(range, &" ".repeat(inserted))
            });
            assert_eq!(replay, after);
            let mut offsets = Vec::new();
            indent.for_each(false, |range, inserted| {
                offsets.push((range.start, range.len(), inserted))
            });
            let mut reversed = Vec::new();
            indent.for_each(true, |range, inserted| {
                reversed.push((range.start, range.len(), inserted))
            });
            assert_eq!(offsets.len(), reversed.len());
        }
        for value in [0, 1, 127, 128, 16383, 16384, usize::MAX] {
            let mut code = Vec::new();
            put(&mut code, value);
            put(&mut code, value);
            let mut cursor = 0;
            assert_eq!(get(&code, &mut cursor), value);
            assert_eq!(get(&code, &mut cursor), value);
            assert_eq!(back(&code, &mut cursor), value);
            assert_eq!(back(&code, &mut cursor), value);
            assert_eq!(cursor, 0);
        }
    }
    #[test]
    fn large_block_uses_one_stream_and_budget_failure_preserves_the_document() {
        let source = "\tx\n".repeat(100_000);
        let mut doc = Document::new(source.clone(), 1_500_000).unwrap();
        let selection = Selection::new(0..source.len(), 0);
        doc.indent_view(0..source.len(), selection, false).unwrap();
        assert!(doc.history_memory_bytes() < 400_000);
        assert_eq!(doc.text().len(), 1_000_000);
        doc.undo().unwrap();
        assert_eq!(doc.text(), source);
        doc.redo().unwrap();
        assert_eq!(doc.text().len(), 1_000_000);
        let revision = doc.revision();
        let snapshot = doc.snapshot();
        assert!(matches!(
            doc.indent_view(
                0..doc.text().len(),
                Selection::new(0..doc.text().len(), 0),
                false
            ),
            Ok(Some(_))
        ));
        let before = doc.snapshot();
        let revision2 = doc.revision();
        assert_eq!(
            doc.indent_view(
                0..doc.text().len(),
                Selection::new(0..doc.text().len(), 0),
                false
            )
            .unwrap_err(),
            Error::Limit
        );
        assert_eq!(doc.revision(), revision2);
        assert_eq!(&*doc.snapshot(), &*before);
        assert!(revision2 > revision);
        assert_ne!(&*snapshot, &*before);
    }
}
