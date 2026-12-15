// Adapts EditorActionUtil and PlainTextSyntaxHighlighterFactory from Rebased.
// Copyright 2000-2026 JetBrains s.r.o. and contributors. Apache-2.0.
use std::ops::Range;

const PROPERTIES: &[u8] = include_bytes!("../assets/navigation/char-properties.bin");

fn flags(ch: char) -> u8 {
    if ch.is_ascii() {
        return match ch {
            'a'..='z' | '0'..='9' => 21,
            'A'..='Z' => 25,
            '$' | '_' | '\0'..='\u{8}' | '\u{e}'..='\u{1b}' | '\u{7f}' => 1,
            '\t'..='\r' | '\u{1c}'..=' ' => 2,
            _ => 0,
        };
    }
    if ch as u32 > 65535 {
        return 0;
    }
    let code = ch as u16;
    let mut low = 0;
    let mut high = PROPERTIES.len() / 5;
    while low < high {
        let middle = (low + high) / 2;
        let end = u16::from_le_bytes([PROPERTIES[middle * 5 + 2], PROPERTIES[middle * 5 + 3]]);
        if end < code {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    PROPERTIES[low * 5 + 4]
}
pub fn whitespace(ch: char) -> bool {
    flags(ch) & 2 != 0
}

pub fn line(text: &str, point: usize) -> Range<usize> {
    text[..point].rfind('\n').map_or(0, |i| i + 1)
        ..text[point..].find('\n').map_or(text.len(), |i| point + i)
}
pub fn column(text: &str) -> usize {
    text.chars().fold(0, |column, c| {
        column + if c == '\t' { 4 - column % 4 } else { 1 }
    })
}
pub fn at_column(text: &str, column: usize) -> usize {
    let mut current = 0;
    for (offset, c) in text.char_indices() {
        let next = current + if c == '\t' { 4 - current % 4 } else { 1 };
        if next > column {
            return offset;
        }
        current = next;
    }
    text.len()
}
pub fn home(text: &str, point: usize) -> usize {
    let range = line(text, point);
    let first = |range: Range<usize>| {
        text[range.clone()]
            .char_indices()
            .find(|(_, c)| !matches!(c, ' ' | '\t'))
            .map(|(i, _)| range.start + i)
    };
    if point > range.start {
        return first(range.clone())
            .filter(|first| *first < point)
            .unwrap_or(range.start);
    }
    let mut previous = range.clone();
    loop {
        if let Some(indent) = first(previous.clone()) {
            return range.start
                + at_column(&text[range.clone()], column(&text[previous.start..indent]));
        }
        if previous.start == 0 {
            return range.start;
        }
        previous = line(text, previous.start - 1);
    }
}
pub fn end(text: &str, point: usize) -> usize {
    let range = line(text, point);
    let trimmed = range.start + text[range.clone()].trim_end_matches([' ', '\t']).len();
    if trimmed == point { range.end } else { trimmed }
}
pub fn vertical(text: &str, point: usize, down: bool, desired: &mut Option<usize>) -> usize {
    let range = line(text, point);
    let column = *desired.get_or_insert_with(|| column(&text[range.start..point]));
    if down && range.end == text.len() {
        return text.len();
    }
    if !down && range.start == 0 {
        return 0;
    }
    let target = line(text, if down { range.end + 1 } else { range.start - 1 });
    target.start + at_column(&text[target.clone()], column)
}

#[derive(Clone, Copy, Debug)]
pub enum Word {
    Next,
    Previous,
    DeleteNext,
    DeletePrevious,
}

fn boundary(text: &str, point: usize, start: bool) -> bool {
    let previous = text[..point].chars().next_back().unwrap_or('\0');
    let current = text[point..].chars().next().unwrap_or('\0');
    let (word, neighbor) = if start {
        (flags(current), flags(previous))
    } else {
        (flags(previous), flags(current))
    };
    word & 1 != 0 && neighbor & 1 == 0 || word & 3 == 0 && neighbor & 3 != 0
}

pub struct WordQuery<'a> {
    text: &'a str,
    point: usize,
    next: bool,
    start: bool,
    end: bool,
    delete: bool,
    limit: usize,
    target: usize,
    quote: Option<Range<usize>>,
}
impl<'a> WordQuery<'a> {
    pub fn new(text: &'a str, point: usize, kind: Word) -> Self {
        let next = matches!(kind, Word::Next | Word::DeleteNext);
        let delete = matches!(kind, Word::DeleteNext | Word::DeletePrevious);
        let range = line(text, point);
        let limit = if next {
            if delete && point < range.end {
                range.end
            } else {
                (range.end + usize::from(range.end < text.len())).min(text.len())
            }
        } else if delete && point > range.start {
            range.start
        } else {
            range.start.saturating_sub(1)
        };
        let mut query = Self {
            text,
            point,
            next,
            start: !next || delete,
            end: next,
            delete,
            limit,
            target: limit,
            quote: None,
        };
        if next {
            for (offset, _) in text[point..limit].char_indices().skip(1) {
                query.consider(point + offset, false);
            }
        } else {
            for (offset, _) in text[limit..point].char_indices() {
                query.consider(limit + offset, false);
            }
        }
        query
    }
    pub fn range(&self) -> Range<usize> {
        let first = line(self.text, self.limit.min(self.point)).start;
        let last = line(self.text, self.limit.max(self.point)).end;
        first..last
    }
    fn consider(&mut self, offset: usize, lexeme: bool) {
        if offset <= self.point.min(self.limit) || offset >= self.point.max(self.limit) {
            return;
        }
        let start = boundary(self.text, offset, true);
        let end = boundary(self.text, offset, false);
        let stop = match (self.start, self.end) {
            (true, true) => lexeme || start || end,
            (true, false) => lexeme && !end || start,
            (false, true) => lexeme && !start || end,
            _ => false,
        };
        if stop && (self.next && offset < self.target || !self.next && offset > self.target) {
            self.target = offset;
        }
    }
    pub fn token(&mut self, range: Range<usize>, changed: bool) {
        if changed
            && range.start > 0
            && !(whitespace(self.text[..range.start].chars().next_back().unwrap())
                && self.text[range.start..]
                    .chars()
                    .next()
                    .is_some_and(whitespace))
        {
            self.consider(range.start, true);
        }
        let value = &self.text[range.clone()];
        if value.len() >= 2
            && matches!(value.as_bytes()[0], b'\'' | b'"')
            && value.as_bytes().first() == value.as_bytes().last()
        {
            self.consider(range.start + 1, true);
            self.consider(range.end - 1, true);
            if self.next && self.target == range.start + 1
                || !self.next && self.target == range.end - 1
            {
                self.quote = Some(range);
            }
        }
    }
    pub fn finish(&self) -> usize {
        if self.delete
            && let Some(quote) = &self.quote
        {
            if self.next && self.target == quote.start + 1 {
                let inside = &self.text[quote.start + 1..quote.end - 1];
                if !inside.is_empty()
                    && !inside.char_indices().skip(1).any(|(offset, _)| {
                        boundary(self.text, quote.start + 1 + offset, true)
                            || boundary(self.text, quote.start + 1 + offset, false)
                    })
                {
                    return quote.end.min(self.limit);
                }
            } else if !self.next && self.target == quote.end - 1 {
                let inside = &self.text[quote.start + 1..quote.end - 1];
                if !inside.is_empty()
                    && !inside.char_indices().skip(1).any(|(offset, _)| {
                        boundary(self.text, quote.start + 1 + offset, true)
                            || boundary(self.text, quote.start + 1 + offset, false)
                    })
                {
                    return quote.start.max(self.limit);
                }
            }
        }
        self.target
    }
    pub fn plain(mut self) -> usize {
        fn kind(c: char) -> u32 {
            if whitespace(c) {
                1
            } else if "{}()[]<>".contains(c) {
                c as u32
            } else {
                0
            }
        }
        let range = self.range();
        let mut cursor = range.start;
        let mut previous = None;
        while cursor < range.end {
            let c = self.text[cursor..].chars().next().unwrap();
            let token = kind(c);
            let start = cursor;
            cursor += c.len_utf8();
            if token <= 1 {
                for c in self.text[cursor..range.end].chars() {
                    if kind(c) != token {
                        break;
                    }
                    cursor += c.len_utf8();
                }
            }
            self.token(start..cursor, previous.is_some_and(|kind| kind != token));
            previous = Some(token);
        }
        self.finish()
    }

    pub fn rust(mut self) -> usize {
        let range = self.range();
        let mut cursor = range.start;
        while cursor < range.end {
            let remaining = &self.text[cursor..range.end];
            let first = remaining.chars().next().unwrap();
            let width = if let Some(width) = crate::keywords::rust_literal_end(remaining.as_bytes())
            {
                width
            } else if whitespace(first) {
                remaining
                    .chars()
                    .take_while(|ch| whitespace(*ch))
                    .map(char::len_utf8)
                    .sum()
            } else if first != '$' && flags(first) & 1 != 0 {
                remaining
                    .chars()
                    .take_while(|&ch| ch != '$' && flags(ch) & 1 != 0)
                    .map(char::len_utf8)
                    .sum()
            } else {
                [
                    "..=", "...", "<<=", ">>=", "::", "->", "=>", "..", "==", "!=", "<=", ">=",
                    "&&", "||", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=",
                ]
                .iter()
                .find(|operator| remaining.starts_with(**operator))
                .map_or(first.len_utf8(), |operator| operator.len())
            };
            if cursor != range.start {
                self.consider(cursor, true);
            }
            let token = &remaining.as_bytes()[..width];
            if width > 2 && matches!(first, '\'' | '"') && token.first() == token.last() {
                self.consider(cursor + 1, true);
                self.consider(cursor + width - 1, true);
            }
            cursor += width;
        }
        self.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_document::{Command, Document, HistoryOutcome, Selection};
    #[derive(serde::Deserialize)]
    struct State {
        text: String,
        caret: usize,
        start: usize,
        end: usize,
    }
    #[derive(serde::Deserialize)]
    struct Case {
        initial: String,
        commands: Vec<String>,
        rust: bool,
        states: std::collections::BTreeMap<String, State>,
    }
    fn offset(text: &str, utf16: &str) -> usize {
        if utf16 == "all" {
            return text.len();
        }
        let wanted: usize = utf16.parse().unwrap();
        let mut used = 0;
        for (i, c) in text.char_indices() {
            if used >= wanted {
                return i;
            }
            used += c.len_utf16();
        }
        text.len()
    }
    #[test]
    fn movement_and_word_deletion_match_native_plain_text_and_rust() {
        let cases: std::collections::BTreeMap<String, Case> =
            serde_json::from_str(include_str!("../tests/data/navigation-oracle.json")).unwrap();
        assert_eq!(cases.len(), 60);
        let mut mismatches = Vec::new();
        for (name, case) in cases {
            let mut document = Document::new(case.initial, 65536).unwrap();
            let mut selection = Selection::caret(document.text().len());
            let mut desired = None;
            for (index, command) in case.commands.iter().enumerate() {
                if let Some(s) = command.strip_prefix("S:") {
                    let (a, b) = s.split_once(',').unwrap();
                    let a = offset(document.text(), a);
                    let b = offset(document.text(), b);
                    selection = Selection::new(a.min(b)..a.max(b), a).with_caret(b);
                    desired = None;
                    document.break_undo_group();
                } else if command == "U" || command == "R" {
                    if let Some(outcome) =
                        document.history(command == "R", &selection, false).unwrap()
                    {
                        selection = match outcome {
                            HistoryOutcome::Change(change) => change.selection,
                            HistoryOutcome::Selection(selection) => selection,
                        };
                    }
                    desired = None;
                } else {
                    let action = command.strip_prefix("K:").unwrap();
                    let extend = action.ends_with("WithSelection");
                    let vertical =
                        action.starts_with("EditorUp") || action.starts_with("EditorDown");
                    let deleting = action.starts_with("EditorDeleteToWord");
                    let target = if action.contains("Word") {
                        let kind = match action {
                            "EditorDeleteToWordStart" => Word::DeletePrevious,
                            "EditorDeleteToWordEnd" => Word::DeleteNext,
                            _ if action.starts_with("EditorPrevious") => Word::Previous,
                            _ => Word::Next,
                        };
                        let query = WordQuery::new(document.text(), selection.caret, kind);
                        if case.rust {
                            query.rust()
                        } else {
                            query.plain()
                        }
                    } else {
                        match action {
                            "EditorLineStart" | "EditorLineStartWithSelection" => {
                                home(document.text(), selection.caret)
                            }
                            "EditorLineEnd" | "EditorLineEndWithSelection" => {
                                end(document.text(), selection.caret)
                            }
                            "EditorTextStartWithSelection" => 0,
                            "EditorTextEnd" | "EditorTextEndWithSelection" => document.text().len(),
                            "EditorUp" | "EditorUpWithSelection" => super::vertical(
                                document.text(),
                                selection.caret,
                                false,
                                &mut desired,
                            ),
                            "EditorDown" | "EditorDownWithSelection" => super::vertical(
                                document.text(),
                                selection.caret,
                                true,
                                &mut desired,
                            ),
                            "EditorLeft" => document.text()[..selection.caret]
                                .char_indices()
                                .next_back()
                                .map_or(0, |(i, _)| i),
                            _ => panic!("Unsupported navigation action {action}"),
                        }
                    };
                    if !vertical {
                        desired = None;
                    }
                    if deleting {
                        let range = if selection.range.is_empty() {
                            selection.caret.min(target)..selection.caret.max(target)
                        } else {
                            selection.range.clone()
                        };
                        if !range.is_empty() {
                            selection = document
                                .replace_command(range, String::new(), selection, Command::Delete)
                                .unwrap()
                                .selection;
                        }
                    } else {
                        document.break_undo_group();
                        if !(action.contains("Word") && target == selection.caret) {
                            let anchor = if extend { selection.anchor } else { target };
                            selection =
                                Selection::new(anchor.min(target)..anchor.max(target), anchor)
                                    .with_caret(target);
                        }
                    }
                }
                let expected = &case.states[&format!("step{}", index + 1)];
                if document.text() != expected.text
                    || selection.caret != expected.caret
                    || selection.range != (expected.start..expected.end)
                {
                    mismatches.push(format!(
                        "{name} {command} step{}: got {} {}..{} {:?}, expected {} {}..{} {:?}",
                        index + 1,
                        selection.caret,
                        selection.range.start,
                        selection.range.end,
                        document.text(),
                        expected.caret,
                        expected.start,
                        expected.end,
                        expected.text
                    ));
                }
            }
        }
        assert!(
            mismatches.is_empty(),
            "{} mismatches:\n{}",
            mismatches.len(),
            mismatches.join("\n")
        );
    }
}
