use crate::editor_document::Selection;
use std::ops::Range;

fn utf16_offset(text: &str, units: usize) -> usize {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= units
        })
        .map(char::len_utf8)
        .sum()
}

fn java_whitespace(c: char) -> bool {
    matches!(c, '\t'..='\r' | '\u{1c}'..=' ' | '\u{1680}' | '\u{2000}'..='\u{2006}' | '\u{2008}'..='\u{200a}' | '\u{2028}'..='\u{2029}' | '\u{205f}' | '\u{3000}')
}

fn offset_for_column(text: impl Iterator<Item = char>, row: usize, column: usize) -> usize {
    let mut current_row = 0;
    let mut current_column = 0;
    let mut offset = 0;
    for c in text {
        if current_row == row {
            let width = if c == '\t' { 4 - current_column % 4 } else { 1 };
            if c == '\n' || current_column + width > column {
                break;
            }
            current_column += width;
        }
        if c == '\n' {
            current_row += 1;
        }
        offset += c.len_utf8();
    }
    offset
}

pub(crate) fn map(
    text: &str,
    range: Range<usize>,
    value: &str,
    expanded: u8,
    whole: bool,
    selection: &Selection,
) -> Selection {
    let start = range.start;
    let end = range.end;
    let inserted = value.len();
    let delta = inserted as isize - range.len() as isize;
    let point = selection.caret;
    let caret = if point < start {
        point
    } else if range.is_empty() && point == start {
        if text[..start]
            .chars()
            .next_back()
            .is_some_and(java_whitespace)
            && value.bytes().all(|c| matches!(c, b' ' | b'\t'))
        {
            point + inserted
        } else {
            point
        }
    } else if point >= end {
        point.checked_add_signed(delta).unwrap()
    } else if point == start {
        point
    } else if whole {
        let prefix = &text[..point];
        let old_row = prefix.bytes().filter(|c| *c == b'\n').count();
        let line_start = prefix.rfind('\n').map_or(0, |offset| offset + 1);
        let column = prefix[line_start..].chars().fold(0, |column, c| {
            column + if c == '\t' { 4 - column % 4 } else { 1 }
        });
        let first_row = text[..start].bytes().filter(|c| *c == b'\n').count();
        if let Some(row) =
            crate::editor_line_diff::translate(&text[range.clone()], value, old_row - first_row)
        {
            offset_for_column(
                text[..start]
                    .chars()
                    .chain(value.chars())
                    .chain(text[end..].chars()),
                row + first_row,
                column,
            )
        } else {
            start + utf16_offset(value, text[start..point].encode_utf16().count())
        }
    } else {
        let units = text[start..point].encode_utf16().count();
        start + utf16_offset(value, units)
    };
    let marker = (!selection.range.is_empty())
        .then(|| selection.range.clone())
        .and_then(|marker| {
            if start > marker.end || start == marker.end && !(range.is_empty() && expanded & 1 != 0)
            {
                Some(marker)
            } else if marker.start > end
                || marker.start == end && !(range.is_empty() && expanded & 2 != 0)
            {
                Some(
                    marker.start.checked_add_signed(delta).unwrap()
                        ..marker.end.checked_add_signed(delta).unwrap(),
                )
            } else if marker.start <= start && end <= marker.end {
                Some(marker.start..marker.end.checked_add_signed(delta).unwrap())
            } else if start <= marker.start && end < marker.end {
                Some(start + inserted..marker.end.checked_add_signed(delta).unwrap())
            } else if marker.start < start {
                Some(marker.start..start)
            } else {
                None
            }
        });
    let Some(marker) = marker.filter(|range| !range.is_empty()) else {
        return Selection::caret(caret);
    };
    let anchor = if selection.anchor == selection.range.end {
        marker.end
    } else {
        marker.start
    };
    Selection::new(marker, anchor).with_caret(caret)
}
