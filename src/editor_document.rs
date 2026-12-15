use crate::editor_file::Lease;
use crate::editor_journal::Journal;
use std::{collections::VecDeque, ops::Range, sync::Arc};
const HISTORY_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub range: Range<usize>,
    pub anchor: usize,
    pub caret: usize,
}

impl Selection {
    pub fn new(range: Range<usize>, anchor: usize) -> Self {
        let caret = if anchor == range.end {
            range.start
        } else {
            range.end
        };
        Self {
            range,
            anchor,
            caret,
        }
    }
    pub fn with_caret(mut self, caret: usize) -> Self {
        self.caret = caret;
        self
    }
    pub fn caret(offset: usize) -> Self {
        Self {
            range: offset..offset,
            anchor: offset,
            caret: offset,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Change {
    pub range: Range<usize>,
    pub inserted: usize,
    pub selection: Selection,
    pub reload: bool,
    mapping: Option<Mapping>,
    inverse: bool,
    sequence: Option<Arc<[Step]>>,
}

#[derive(Clone, Debug)]
struct Step {
    range: Range<usize>,
    inserted: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Typing,
    Delete,
    Tab,
}

#[derive(Clone, Debug)]
struct Replacement {
    range: Range<usize>,
    old: String,
    new: String,
    expanded: u8,
}

#[derive(Clone, Debug)]
enum Mapping {
    Batch(Arc<[Replacement]>),
    Indent(Arc<crate::editor_indent::Indent>),
    Journal(Arc<Journal>),
}

impl Change {
    /// Visit replacements in application order. Batch replacements run from right to left.
    pub fn for_each_replacement(&self, mut visit: impl FnMut(Range<usize>, usize)) {
        if let Some(sequence) = &self.sequence {
            for step in sequence.iter() {
                visit(step.range.clone(), step.inserted);
            }
            return;
        }
        let Some(mapping) = &self.mapping else {
            visit(self.range.clone(), self.inserted);
            return;
        };
        let Mapping::Batch(mapping) = mapping else {
            match mapping {
                Mapping::Indent(indent) => indent.for_each(self.inverse, visit),
                Mapping::Journal(journal) => journal.for_each(self.inverse, visit),
                Mapping::Batch(_) => unreachable!(),
            }
            return;
        };
        let mut shift: isize = mapping
            .iter()
            .map(|edit| edit.new.len() as isize - edit.old.len() as isize)
            .sum();
        for edit in mapping.iter().rev() {
            shift -= edit.new.len() as isize - edit.old.len() as isize;
            if self.inverse {
                let start = edit
                    .range
                    .start
                    .checked_add_signed(shift)
                    .expect("bounded edit position");
                visit(start..start + edit.new.len(), edit.old.len());
            } else {
                visit(edit.range.clone(), edit.new.len());
            }
        }
    }

    pub fn map_offset(&self, offset: usize, text: &str) -> usize {
        let mut next = if let Some(sequence) = &self.sequence {
            sequence.iter().fold(offset, |offset, step| {
                if offset <= step.range.start {
                    offset
                } else if offset >= step.range.end {
                    offset - step.range.len() + step.inserted
                } else {
                    step.range.start + (offset - step.range.start).min(step.inserted)
                }
            })
        } else if matches!(
            &self.mapping,
            Some(Mapping::Indent(_) | Mapping::Journal(_))
        ) {
            let mut next = offset;
            self.for_each_replacement(|range, inserted| {
                next = if next <= range.start {
                    next
                } else if next >= range.end {
                    next - range.len() + inserted
                } else {
                    range.start + (next - range.start).min(inserted)
                };
            });
            next
        } else if let Some(Mapping::Batch(mapping)) = &self.mapping {
            let mut shift = 0isize;
            let mut forward_shift = 0isize;
            let mut result = None;
            for edit in mapping.iter() {
                let (start, end, inserted) = if self.inverse {
                    let start = edit.range.start.checked_add_signed(forward_shift).unwrap();
                    (start, start + edit.new.len(), edit.range.len())
                } else {
                    (edit.range.start, edit.range.end, edit.new.len())
                };
                if offset <= start {
                    result = Some(offset.checked_add_signed(shift).unwrap());
                    break;
                }
                if offset < end {
                    result = Some(
                        start.checked_add_signed(shift).unwrap() + (offset - start).min(inserted),
                    );
                    break;
                }
                shift += inserted as isize - (end - start) as isize;
                forward_shift += edit.new.len() as isize - edit.range.len() as isize;
            }
            result.unwrap_or_else(|| offset.checked_add_signed(shift).unwrap())
        } else if offset <= self.range.start {
            offset
        } else if offset >= self.range.end {
            offset - self.range.len() + self.inserted
        } else {
            self.range.start + (offset - self.range.start).min(self.inserted)
        }
        .min(text.len());
        while !text.is_char_boundary(next) {
            next -= 1;
        }
        next
    }

    pub fn map_selection(&self, selection: &Selection, text: &str) -> Selection {
        Selection::new(
            self.map_offset(selection.range.start, text)
                ..self.map_offset(selection.range.end, text),
            self.map_offset(selection.anchor, text),
        )
        .with_caret(self.map_offset(selection.caret, text))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Limit,
    InvalidRange,
}

#[derive(Debug)]
pub enum HistoryOutcome {
    Selection(Selection),
    Change(Change),
}

struct Edit {
    start: usize,
    old: String,
    new: String,
    selection: Selection,
    after_selection: Option<Box<Selection>>,
    reload: bool,
    mapping: Option<Mapping>,
}

struct HistoryGroup {
    command: Option<Command>,
    edits: HistoryEdits,
    heap_bytes: usize,
    editor_state: bool,
}

enum HistoryEdits {
    Rich(Vec<Edit>),
    Text(Arc<Journal>),
}

impl HistoryGroup {
    fn new(edit: Edit, command: Option<Command>) -> Self {
        let heap_bytes = edit.heap_bytes();
        let edits = if command.is_some() && edit.mapping.is_none() && !edit.reload {
            let after = edit.after_selection.as_ref().map_or_else(
                || Selection::caret(edit.start + edit.new.len()),
                |selection| (**selection).clone(),
            );
            HistoryEdits::Text(Arc::new(Journal::new(
                edit.start,
                edit.old,
                edit.new,
                edit.selection,
                after,
            )))
        } else {
            HistoryEdits::Rich(vec![edit])
        };
        Self {
            command,
            edits,
            heap_bytes,
            editor_state: true,
        }
    }
    fn push(&mut self, edit: Edit) {
        match &mut self.edits {
            HistoryEdits::Rich(edits) => {
                self.heap_bytes += edit.heap_bytes();
                edits.push(edit);
            }
            HistoryEdits::Text(journal) => {
                debug_assert!(edit.mapping.is_none() && !edit.reload);
                let after = edit.after_selection.as_ref().map_or_else(
                    || Selection::caret(edit.start + edit.new.len()),
                    |selection| (**selection).clone(),
                );
                Arc::make_mut(journal).push(edit.start, &edit.old, &edit.new, after);
            }
        }
    }
    fn memory_bytes(&self) -> usize {
        match &self.edits {
            HistoryEdits::Rich(edits) => {
                self.heap_bytes + edits.capacity() * std::mem::size_of::<Edit>()
            }
            HistoryEdits::Text(journal) => journal.heap_bytes(),
        }
    }
    fn bytes(&self) -> usize {
        match &self.edits {
            HistoryEdits::Rich(edits) => edits.iter().map(Edit::bytes).sum(),
            HistoryEdits::Text(journal) => journal.bytes(),
        }
    }
    fn peak_size(&self, mut size: usize, inverse: bool) -> usize {
        let HistoryEdits::Rich(edits) = &self.edits else {
            let HistoryEdits::Text(journal) = &self.edits else {
                unreachable!()
            };
            return journal.peak_size(size, inverse);
        };
        let mut peak = size;
        if inverse {
            for edit in edits.iter().rev() {
                size = size.checked_add_signed(-edit.delta()).unwrap();
                peak = peak.max(size);
            }
        } else {
            for edit in edits {
                size = size.checked_add_signed(edit.delta()).unwrap();
                peak = peak.max(size);
            }
        }
        peak
    }
}
impl Edit {
    fn heap_bytes(&self) -> usize {
        self.old.capacity()
            + self.new.capacity()
            + self
                .after_selection
                .as_ref()
                .map_or(0, |_| std::mem::size_of::<Selection>())
            + self.mapping.as_ref().map_or(0, |mapping| match mapping {
                Mapping::Batch(mapping) => {
                    std::mem::size_of_val(&**mapping)
                        + mapping
                            .iter()
                            .map(|part| part.old.capacity() + part.new.capacity())
                            .sum::<usize>()
                }
                Mapping::Indent(indent) => indent.heap_bytes(),
                Mapping::Journal(journal) => journal.heap_bytes(),
            })
    }
    fn bytes(&self) -> usize {
        self.old.len()
            + self.new.len()
            + self.mapping.as_ref().map_or(0, |mapping| match mapping {
                Mapping::Batch(mapping) => {
                    std::mem::size_of_val(&**mapping)
                        + mapping
                            .iter()
                            .map(|part| part.old.len() + part.new.len())
                            .sum::<usize>()
                }
                Mapping::Indent(indent) => indent.heap_bytes(),
                Mapping::Journal(journal) => journal.bytes(),
            })
    }
    fn delta(&self) -> isize {
        self.mapping.as_ref().map_or(
            self.new.len() as isize - self.old.len() as isize,
            |mapping| match mapping {
                Mapping::Batch(mapping) => mapping
                    .iter()
                    .map(|part| part.new.len() as isize - part.old.len() as isize)
                    .sum(),
                Mapping::Indent(indent) => indent.delta(),
                Mapping::Journal(journal) => journal.delta(),
            },
        )
    }
}

/// Text, line metadata, and undo history shared by editor views on the UI thread.
pub struct Document {
    text: Arc<String>,
    revision: u64,
    line_starts: Vec<u32>,
    max_columns: usize,
    max_column_rows: usize,
    limit: usize,
    budget: Option<Lease>,
    history_budget: Option<Lease>,
    undo: VecDeque<HistoryGroup>,
    redo: Vec<HistoryGroup>,
    history_bytes: usize,
    history_heap_bytes: usize,
    command: Option<Command>,
}

impl Document {
    pub fn new(text: String, limit: usize) -> Result<Self, Error> {
        Self::from_shared(Arc::new(text), limit)
    }

    pub fn from_shared(text: Arc<String>, limit: usize) -> Result<Self, Error> {
        if text.len() > limit || text.len() > u32::MAX as usize {
            return Err(Error::Limit);
        }
        let mut document = Self {
            text,
            revision: 0,
            line_starts: Vec::new(),
            max_columns: 0,
            max_column_rows: 0,
            limit,
            budget: None,
            history_budget: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            history_bytes: 0,
            history_heap_bytes: 0,
            command: None,
        };
        document.index_lines();
        document.revision = 0;
        Ok(document)
    }

    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn snapshot(&self) -> Arc<String> {
        self.text.clone()
    }

    pub fn compact_text(&mut self) -> bool {
        if self.line_starts.capacity() / 2 > self.line_starts.len() {
            self.line_starts.shrink_to_fit();
        }
        let Some(text) = Arc::get_mut(&mut self.text) else {
            return false;
        };
        text.shrink_to_fit();
        true
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn line_starts(&self) -> &[u32] {
        &self.line_starts
    }
    pub fn max_columns(&self) -> usize {
        self.max_columns
    }
    pub fn history_bytes(&self) -> usize {
        self.history_bytes
    }
    pub fn history_memory_bytes(&self) -> usize {
        self.history_heap_bytes
            + (self.undo.capacity() + self.redo.capacity()) * std::mem::size_of::<HistoryGroup>()
    }

    pub fn retained_bytes(&self) -> usize {
        self.text.capacity()
            + self.line_starts.capacity() * std::mem::size_of::<u32>()
            + self.history_memory_bytes()
    }

    pub fn attach_history_budget(&mut self, mut lease: Lease) {
        assert!(
            lease.resize(self.history_memory_bytes()),
            "an empty history fits the budget"
        );
        self.history_budget = Some(lease);
    }

    fn account_history(&mut self) -> bool {
        let bytes = self.history_memory_bytes();
        bytes <= HISTORY_LIMIT
            && self
                .history_budget
                .as_mut()
                .is_none_or(|lease| lease.resize(bytes))
    }

    pub fn attach_budget(&mut self, mut lease: Lease) -> Result<(), Error> {
        if !lease.resize(self.text.len()) {
            return Err(Error::Limit);
        }
        self.budget = Some(lease);
        Ok(())
    }

    fn reserve(&mut self, bytes: usize) -> Result<(), Error> {
        if bytes > self.limit
            || bytes > u32::MAX as usize
            || self
                .budget
                .as_mut()
                .is_some_and(|lease| !lease.resize(bytes))
        {
            Err(Error::Limit)
        } else {
            Ok(())
        }
    }

    fn index_lines(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.line_starts.clear();
        self.line_starts.push(0);
        self.max_columns = 0;
        let mut start = 0;
        for (index, byte) in self.text.bytes().enumerate() {
            if byte == b'\n' {
                self.max_columns = self.max_columns.max(index - start);
                self.line_starts.push((index + 1) as u32);
                start = index + 1;
            }
        }
        self.max_columns = self.max_columns.max(self.text.len() - start);
        self.max_column_rows = (0..self.line_starts.len())
            .filter(|row| self.line_range(*row).len() == self.max_columns)
            .count();
    }

    fn index_replacement(&mut self, range: Range<usize>, inserted: &str) {
        let delta = inserted.len() as isize - range.len() as isize;
        let old_len = self.text.len().checked_add_signed(-delta).unwrap();
        let first = self.row_for_offset(range.start);
        let last = self.row_for_offset(range.end);
        let removed_max = (first..=last)
            .filter(|row| {
                let start = self.line_starts[*row] as usize;
                let end = self
                    .line_starts
                    .get(*row + 1)
                    .map_or(old_len, |start| *start as usize - 1);
                end - start == self.max_columns
            })
            .count();
        self.max_column_rows -= removed_max;
        self.line_starts.drain(first + 1..last + 1);
        if delta != 0 {
            for start in &mut self.line_starts[first + 1..] {
                *start = (*start as usize).checked_add_signed(delta).unwrap() as u32;
            }
        }
        let count = inserted.bytes().filter(|byte| *byte == b'\n').count();
        if count > 0 {
            let positions = inserted.bytes().enumerate().filter_map(|(index, byte)| {
                (byte == b'\n').then_some((range.start + index + 1) as u32)
            });
            self.line_starts.splice(first + 1..first + 1, positions);
        }
        let mut maximum = 0;
        let mut maximum_rows = 0;
        for row in first..=first + count {
            let width = self.line_range(row).len();
            if width > maximum {
                maximum = width;
                maximum_rows = 1;
            } else if width == maximum {
                maximum_rows += 1;
            }
        }
        if maximum > self.max_columns {
            self.max_columns = maximum;
            self.max_column_rows = maximum_rows;
        } else if maximum == self.max_columns {
            self.max_column_rows += maximum_rows;
        } else if self.max_column_rows == 0 {
            self.max_columns = 0;
            self.max_column_rows = 0;
            for row in 0..self.line_starts.len() {
                let width = self.line_range(row).len();
                if width > self.max_columns {
                    self.max_columns = width;
                    self.max_column_rows = 1;
                } else if width == self.max_columns {
                    self.max_column_rows += 1;
                }
            }
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn row_for_offset(&self, offset: usize) -> usize {
        self.line_starts
            .partition_point(|start| *start as usize <= offset)
            .saturating_sub(1)
    }

    pub fn selected_lines(&self, selection: &Selection) -> Range<usize> {
        let end = selection.range.end.min(self.text.len());
        let first = self.row_for_offset(selection.range.start.min(end));
        let last = if end == self.text.len() {
            self.line_starts.len()
        } else {
            self.row_for_offset(end)
        };
        first..last + 1
    }

    pub fn line_range(&self, row: usize) -> Range<usize> {
        self.line_starts[row] as usize
            ..self
                .line_starts
                .get(row + 1)
                .map_or(self.text.len(), |start| *start as usize - 1)
    }

    pub fn break_undo_group(&mut self) {
        self.command = None;
    }

    fn record(&mut self, edit: Edit, command: Option<Command>) {
        for group in self.redo.drain(..) {
            self.history_bytes -= group.bytes();
            self.history_heap_bytes -= group.memory_bytes();
        }
        self.history_bytes += edit.bytes();
        if command.is_some()
            && self.command == command
            && let Some(group) = self.undo.back_mut()
            && group.command == command
        {
            self.history_heap_bytes -= group.memory_bytes();
            group.push(edit);
            self.history_heap_bytes += group.memory_bytes();
        } else {
            let group = HistoryGroup::new(edit, command);
            self.history_heap_bytes += group.memory_bytes();
            self.undo.push_back(group);
        }
        self.command = command;
        while self.undo.len() > 512 || !self.account_history() {
            if let Some(group) = self.undo.pop_front() {
                self.history_bytes -= group.bytes();
                self.history_heap_bytes -= group.memory_bytes();
            } else {
                self.undo = VecDeque::new();
                self.redo = Vec::new();
            }
        }
    }

    fn delta(&self, text: &str, selection: Selection, reload: bool) -> Change {
        let prefix: usize = self
            .text
            .chars()
            .zip(text.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let suffix: usize = self.text[prefix..]
            .chars()
            .rev()
            .zip(text[prefix..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        Change {
            range: prefix..self.text.len() - suffix,
            inserted: text.len() - prefix - suffix,
            selection,
            reload,
            mapping: None,
            inverse: false,
            sequence: None,
        }
    }

    pub fn set_text(&mut self, text: String, selection: Selection) -> Result<Change, Error> {
        self.reserve(text.len())?;
        let change = self.delta(&text, selection, false);
        self.text = Arc::new(text);
        self.undo = VecDeque::new();
        self.redo = Vec::new();
        self.history_bytes = 0;
        self.history_heap_bytes = 0;
        self.account_history();
        self.command = None;
        self.index_lines();
        Ok(change)
    }

    pub fn replace(
        &mut self,
        range: Range<usize>,
        value: String,
        selection: Selection,
    ) -> Result<Change, Error> {
        self.replace_mapped(range, value, selection, None, false, None)
    }

    pub fn replace_command(
        &mut self,
        range: Range<usize>,
        value: String,
        selection: Selection,
        command: Command,
    ) -> Result<Change, Error> {
        self.replace_mapped(range, value, selection, None, false, Some(command))
    }

    fn replace_mapped(
        &mut self,
        range: Range<usize>,
        value: String,
        selection: Selection,
        mapping: Option<Mapping>,
        preserve: bool,
        command: Option<Command>,
    ) -> Result<Change, Error> {
        let initial = range.clone();
        let (range, value) = if preserve {
            self.trim_replacement(range, value)?
        } else {
            (range, value)
        };
        if range.start > range.end
            || range.end > self.text.len()
            || !self.text.is_char_boundary(range.start)
            || !self.text.is_char_boundary(range.end)
        {
            return Err(Error::InvalidRange);
        }
        self.reserve(self.text.len() - range.len() + value.len())?;
        let mut change = Change {
            range: range.clone(),
            inserted: value.len(),
            selection: Selection::caret(range.start + value.len()),
            reload: false,
            mapping: mapping.clone(),
            inverse: false,
            sequence: None,
        };
        let mut edit = Edit {
            start: range.start,
            old: self.text[range.clone()].to_owned(),
            new: value,
            selection: selection.clone(),
            after_selection: None,
            reload: false,
            mapping,
        };
        if preserve {
            let expanded =
                u8::from(initial.start < range.start) | (u8::from(initial.end > range.end) << 1);
            change.selection = crate::editor_caret::map(
                &self.text,
                range.clone(),
                &edit.new,
                expanded,
                range.start == 0 && range.end == self.text.len() && !self.text.is_empty(),
                &selection,
            );
            edit.after_selection = Some(Box::new(change.selection.clone()));
        }
        Arc::make_mut(&mut self.text).replace_range(range.clone(), &edit.new);
        self.index_replacement(range, &edit.new);
        self.record(edit, command);
        Ok(change)
    }

    pub fn replace_preserving_selection(
        &mut self,
        range: Range<usize>,
        value: String,
        selection: Selection,
    ) -> Result<Change, Error> {
        self.replace_preserving_selection_in_context(range, value, selection, true)
    }

    fn trim_replacement(
        &self,
        range: Range<usize>,
        mut value: String,
    ) -> Result<(Range<usize>, String), Error> {
        let old = self.text.get(range.clone()).ok_or(Error::InvalidRange)?;
        let prefix: usize = old
            .chars()
            .zip(value.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let suffix: usize = old[prefix..]
            .chars()
            .rev()
            .zip(value[prefix..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        value.truncate(value.len() - suffix);
        value.drain(..prefix);
        if prefix + suffix > 0 {
            value.shrink_to_fit();
        }
        Ok((range.start + prefix..range.end - suffix, value))
    }

    pub fn replace_preserving_selection_in_context(
        &mut self,
        range: Range<usize>,
        value: String,
        selection: Selection,
        capture_editor: bool,
    ) -> Result<Change, Error> {
        let change = self.replace_mapped(range, value, selection, None, true, None)?;
        if !capture_editor && let Some(group) = self.undo.back_mut() {
            group.editor_state = false;
        }
        Ok(change)
    }

    pub fn replace_batch(
        &mut self,
        edits: Vec<crate::diff_edit::Modification>,
        selection: Selection,
    ) -> Result<Option<Change>, Error> {
        self.replace_batch_in_context(edits, selection, true)
    }

    pub fn replace_batch_in_context(
        &mut self,
        edits: Vec<crate::diff_edit::Modification>,
        selection: Selection,
        capture_editor: bool,
    ) -> Result<Option<Change>, Error> {
        let Some(first) = edits.first() else {
            return Ok(None);
        };
        let start = first.range.start;
        let mut end = start;
        let mut full_len = self.text.len();
        for edit in &edits {
            if edit.range.start < end
                || edit.range.start > edit.range.end
                || edit.range.end > self.text.len()
                || !self.text.is_char_boundary(edit.range.start)
                || !self.text.is_char_boundary(edit.range.end)
            {
                return Err(Error::InvalidRange);
            }
            full_len = full_len
                .checked_sub(edit.range.len())
                .and_then(|n| n.checked_add(edit.text.len()))
                .ok_or(Error::Limit)?;
            end = edit.range.end;
        }
        if full_len > self.limit {
            return Err(Error::Limit);
        }
        if edits.len() == 1 {
            let edit = edits.into_iter().next().unwrap();
            return self
                .replace_preserving_selection_in_context(
                    edit.range,
                    edit.text,
                    selection,
                    capture_editor,
                )
                .map(Some);
        }
        self.reserve(full_len)?;
        let mut mapping = Vec::with_capacity(edits.len());
        for edit in edits {
            let initial = edit.range.clone();
            let (range, new) = self.trim_replacement(edit.range, edit.text)?;
            if range.is_empty() && new.is_empty() {
                continue;
            }
            mapping.push(Replacement {
                expanded: u8::from(initial.start < range.start)
                    | (u8::from(initial.end > range.end) << 1),
                old: self.text[range.clone()].to_owned(),
                range,
                new,
            });
        }
        if mapping.is_empty() {
            return Ok(None);
        }
        let mapping: Arc<[Replacement]> = mapping.into();
        let mut after_selection = selection.clone();
        let (range, inserted) =
            self.apply_replacements(&mapping, false, Some(&mut after_selection), true);
        let mapping = Mapping::Batch(mapping);
        let mut change = Change {
            range,
            inserted,
            selection: selection.clone(),
            reload: false,
            mapping: Some(mapping.clone()),
            inverse: false,
            sequence: None,
        };
        change.selection = after_selection;
        self.record(
            Edit {
                start,
                old: String::new(),
                new: String::new(),
                selection,
                after_selection: Some(Box::new(change.selection.clone())),
                reload: false,
                mapping: Some(mapping),
            },
            None,
        );
        self.index_lines();
        if !capture_editor && let Some(group) = self.undo.back_mut() {
            group.editor_state = false;
        }
        Ok(Some(change))
    }

    fn apply_replacements(
        &mut self,
        mapping: &[Replacement],
        inverse: bool,
        mut selection: Option<&mut Selection>,
        initial: bool,
    ) -> (Range<usize>, usize) {
        let delta: isize = mapping
            .iter()
            .map(|part| part.new.len() as isize - part.old.len() as isize)
            .sum();
        let end = mapping.last().unwrap().range.end;
        let range = mapping[0].range.start..if inverse {
            end.checked_add_signed(delta).unwrap()
        } else {
            end
        };
        let length = range
            .len()
            .checked_add_signed(if inverse { -delta } else { delta })
            .unwrap();
        if let Some(selection) = &mut selection {
            let mut shift = delta;
            for part in mapping.iter().rev() {
                shift -= part.new.len() as isize - part.old.len() as isize;
                let (edit, value) = if inverse {
                    let start = part.range.start.checked_add_signed(shift).unwrap();
                    (start..start + part.new.len(), &part.old)
                } else {
                    (part.range.clone(), &part.new)
                };
                **selection = crate::editor_caret::map(
                    &self.text,
                    edit,
                    value,
                    if initial && !inverse {
                        part.expanded
                    } else {
                        0
                    },
                    false,
                    selection,
                );
            }
        }
        let mut text = String::with_capacity(length);
        let mut cursor = range.start;
        let mut forward_shift = 0isize;
        for part in mapping {
            let (start, end, value) = if inverse {
                let start = part.range.start.checked_add_signed(forward_shift).unwrap();
                (start, start + part.new.len(), &part.old)
            } else {
                (part.range.start, part.range.end, &part.new)
            };
            text.push_str(&self.text[cursor..start]);
            text.push_str(value);
            cursor = end;
            forward_shift += part.new.len() as isize - part.old.len() as isize;
        }
        text.push_str(&self.text[cursor..range.end]);
        Arc::make_mut(&mut self.text).replace_range(range.clone(), &text);
        (range, length)
    }

    pub fn indent_view(
        &mut self,
        view: Range<usize>,
        selection: Selection,
        outdent: bool,
    ) -> Result<Option<Change>, Error> {
        let text = self.text.get(view.clone()).ok_or(Error::InvalidRange)?;
        let Some(indent) = crate::editor_indent::Indent::new(
            text,
            &selection,
            outdent,
            view.start,
            self.text.len(),
            self.limit,
        )?
        else {
            self.break_undo_group();
            return Ok(None);
        };
        let len = self
            .text
            .len()
            .checked_add_signed(indent.delta())
            .ok_or(Error::Limit)?;
        self.reserve(len)?;
        let before = Selection::new(
            selection.range.start + view.start..selection.range.end + view.start,
            selection.anchor + view.start,
        )
        .with_caret(selection.caret + view.start);
        let after = indent.after.clone();
        let (range, inserted) = indent.bounds(false);
        let text = indent.apply(&self.text, false);
        self.text = Arc::new(text);
        let mapping = Mapping::Indent(Arc::new(indent));
        self.record(
            Edit {
                start: range.start,
                old: String::new(),
                new: String::new(),
                selection: before,
                after_selection: Some(Box::new(after.clone())),
                reload: false,
                mapping: Some(mapping.clone()),
            },
            None,
        );
        self.index_lines();
        Ok(Some(Change {
            range,
            inserted,
            selection: after,
            reload: false,
            mapping: Some(mapping),
            inverse: false,
            sequence: None,
        }))
    }

    pub fn reload(&mut self, text: String, selection: Selection) -> Result<Change, Error> {
        self.reserve(text.len())?;
        let mut change = self.delta(&text, selection.clone(), true);
        change.selection = crate::editor_caret::map(
            &self.text,
            change.range.clone(),
            &text[change.range.start..change.range.start + change.inserted],
            u8::from(change.range.start > 0) | (u8::from(change.range.end < self.text.len()) << 1),
            !self.text.is_empty(),
            &selection,
        );
        self.record(
            Edit {
                start: change.range.start,
                old: self.text[change.range.clone()].to_owned(),
                new: text[change.range.start..change.range.start + change.inserted].to_owned(),
                selection,
                after_selection: Some(Box::new(change.selection.clone())),
                reload: true,
                mapping: None,
            },
            None,
        );
        self.text = Arc::new(text);
        self.index_lines();
        Ok(change)
    }

    fn apply_history_group(
        &mut self,
        group: &HistoryGroup,
        inverse: bool,
        current: Option<&Selection>,
    ) -> Change {
        if let HistoryEdits::Text(journal) = &group.edits {
            debug_assert!(current.is_none());
            journal.apply(Arc::make_mut(&mut self.text), inverse);
            let (range, inserted) = journal.bounds(inverse);
            return Change {
                range,
                inserted,
                selection: if inverse {
                    journal.before().clone()
                } else {
                    journal.after().clone()
                },
                reload: false,
                mapping: Some(Mapping::Journal(journal.clone())),
                inverse,
                sequence: None,
            };
        }
        let HistoryEdits::Rich(edits) = &group.edits else {
            unreachable!()
        };
        let mut sequence = Vec::new();
        let mut first = None;
        let mut last = None;
        let mut start = usize::MAX;
        let mut end = 0;
        let mut delta = 0isize;
        let count = edits.len();
        let mut mapped_selection = current.cloned();
        for index in 0..count {
            let edit = &edits[if inverse { count - 1 - index } else { index }];
            let (range, inserted) = if let Some(mapping) = &edit.mapping {
                match mapping {
                    Mapping::Batch(mapping) => {
                        self.apply_replacements(mapping, inverse, mapped_selection.as_mut(), false)
                    }
                    Mapping::Indent(indent) => {
                        self.text = Arc::new(indent.apply(&self.text, inverse));
                        indent.bounds(inverse)
                    }
                    Mapping::Journal(journal) => {
                        journal.apply(Arc::make_mut(&mut self.text), inverse);
                        journal.bounds(inverse)
                    }
                }
            } else {
                let range = edit.start
                    ..edit.start
                        + if inverse {
                            edit.new.len()
                        } else {
                            edit.old.len()
                        };
                let value = if inverse { &edit.old } else { &edit.new };
                if let Some(selection) = &mut mapped_selection {
                    *selection = crate::editor_caret::map(
                        &self.text,
                        range.clone(),
                        value,
                        0,
                        range.start == 0 && range.end == self.text.len() && !self.text.is_empty(),
                        selection,
                    );
                }
                Arc::make_mut(&mut self.text).replace_range(range.clone(), value);
                (range, value.len())
            };
            let mut change = Change {
                range,
                inserted,
                selection: if inverse {
                    edit.selection.clone()
                } else {
                    edit.after_selection.as_ref().map_or_else(
                        || Selection::caret(edit.start + edit.new.len()),
                        |selection| (**selection).clone(),
                    )
                },
                reload: edit.reload,
                mapping: edit.mapping.clone(),
                inverse,
                sequence: None,
            };
            if let Some(selection) = &mapped_selection {
                change.selection = selection.clone();
            }
            if count > 1 {
                change.for_each_replacement(|range, inserted| {
                    start = start.min(range.start);
                    end = end.max((range.end as isize - delta).max(0) as usize);
                    delta += inserted as isize - range.len() as isize;
                    sequence.push(Step { range, inserted });
                });
            }
            if first.is_none() {
                first = Some(change.clone());
            }
            last = Some(change);
        }
        if count == 1 {
            return first.unwrap();
        }
        let last = last.unwrap();
        Change {
            range: start..end,
            inserted: (end - start).checked_add_signed(delta).unwrap(),
            selection: last.selection,
            reload: edits.iter().any(|edit| edit.reload),
            mapping: None,
            inverse,
            sequence: Some(sequence.into()),
        }
    }

    pub fn history_selection(&self, redo: bool) -> Option<Selection> {
        let group = if redo {
            self.redo.last()?
        } else {
            self.undo.back()?
        };
        if !group.editor_state {
            return None;
        }
        if let HistoryEdits::Text(journal) = &group.edits {
            return Some(
                if redo {
                    journal.before()
                } else {
                    journal.after()
                }
                .clone(),
            );
        }
        let HistoryEdits::Rich(edits) = &group.edits else {
            unreachable!()
        };
        if redo {
            Some(edits.first()?.selection.clone())
        } else {
            let edit = edits.last()?;
            Some(edit.after_selection.as_ref().map_or_else(
                || Selection::caret(edit.start + edit.new.len()),
                |selection| (**selection).clone(),
            ))
        }
    }

    pub fn history(
        &mut self,
        redo: bool,
        current: &Selection,
        transparent: bool,
    ) -> Result<Option<HistoryOutcome>, Error> {
        if self.text.get(current.range.clone()).is_none()
            || !self.text.is_char_boundary(current.caret)
            || !self.text.is_char_boundary(current.anchor)
        {
            return Err(Error::InvalidRange);
        }
        self.break_undo_group();
        if !transparent
            && let Some(selection) = self.history_selection(redo)
            && (selection.range != current.range || selection.caret != current.caret)
        {
            return Ok(Some(HistoryOutcome::Selection(selection)));
        }
        let capture_editor = if redo {
            self.redo.last()
        } else {
            self.undo.back()
        }
        .is_none_or(|group| group.editor_state);
        let selection = (!capture_editor).then_some(current);
        let change = if redo {
            self.redo_selected(selection)?
        } else {
            self.undo_selected(selection)?
        };
        Ok(change.map(HistoryOutcome::Change))
    }

    pub fn undo(&mut self) -> Result<Option<Change>, Error> {
        self.undo_selected(None)
    }

    fn undo_selected(&mut self, current: Option<&Selection>) -> Result<Option<Change>, Error> {
        self.break_undo_group();
        let Some(group) = self.undo.pop_back() else {
            return Ok(None);
        };
        if let Err(error) = self.reserve(group.peak_size(self.text.len(), true)) {
            self.undo.push_back(group);
            return Err(error);
        }
        self.prepare_history_slot(true);
        let change = self.apply_history_group(&group, true, current);
        self.reserve(self.text.len())
            .expect("the reserved final history size");
        self.redo.push(group);
        self.index_lines();
        Ok(Some(change))
    }

    pub fn redo(&mut self) -> Result<Option<Change>, Error> {
        self.redo_selected(None)
    }

    fn redo_selected(&mut self, current: Option<&Selection>) -> Result<Option<Change>, Error> {
        self.break_undo_group();
        let Some(group) = self.redo.pop() else {
            return Ok(None);
        };
        if let Err(error) = self.reserve(group.peak_size(self.text.len(), false)) {
            self.redo.push(group);
            return Err(error);
        }
        self.prepare_history_slot(false);
        let change = self.apply_history_group(&group, false, current);
        self.reserve(self.text.len())
            .expect("the reserved final history size");
        self.undo.push_back(group);
        self.index_lines();
        Ok(Some(change))
    }

    fn prepare_history_slot(&mut self, to_redo: bool) {
        if to_redo {
            self.redo.reserve(1);
        } else {
            self.undo.reserve(1);
        }
        if self.account_history() {
            return;
        }
        self.undo.shrink_to_fit();
        self.redo.shrink_to_fit();
        if to_redo {
            self.redo.reserve_exact(1);
        } else {
            self.undo.reserve_exact(1);
        }
        while !self.account_history() {
            let evicted = if let Some(group) = self.undo.pop_front() {
                group
            } else if !self.redo.is_empty() {
                self.redo.remove(0)
            } else {
                unreachable!("one recorded group fits the history budget")
            };
            self.history_bytes -= evicted.bytes();
            self.history_heap_bytes -= evicted.memory_bytes();
            self.undo.shrink_to_fit();
            self.redo.shrink_to_fit();
            if to_redo {
                self.redo.reserve_exact(1);
            } else {
                self.undo.reserve_exact(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_file::Budget;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn history_budget_is_shared_and_released_when_a_document_closes() {
        let budget = Budget::new(4096);
        let mut first = Document::new("short".into(), 8192).unwrap();
        let mut second = Document::new("short".into(), 8192).unwrap();
        first.attach_history_budget(budget.reserve(0).unwrap());
        second.attach_history_budget(budget.reserve(0).unwrap());
        first
            .replace(0..5, "a".repeat(2400), Selection::caret(5))
            .unwrap();
        second
            .replace(0..5, "b".repeat(2400), Selection::caret(5))
            .unwrap();
        assert!(budget.used() <= 4096);
        assert_eq!(second.text().len(), 2400);
        assert_eq!(
            budget.used(),
            first.history_memory_bytes() + second.history_memory_bytes()
        );
        drop(first);
        assert_eq!(budget.used(), second.history_memory_bytes());
        second
            .set_text("fresh".into(), Selection::caret(5))
            .unwrap();
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn compacting_cached_text_releases_capacity_without_copying_shared_snapshots() {
        let mut initial = String::with_capacity(1024 * 1024);
        initial.push_str("original");
        let mut document = Document::new(initial, 1024).unwrap();
        let selection = Selection::caret(8);
        document
            .replace(8..8, "x".into(), selection.clone())
            .unwrap();
        let revision = document.revision();
        let history = document.history_memory_bytes();
        let snapshot = document.snapshot();
        assert!(!document.compact_text());
        assert!(Arc::ptr_eq(&snapshot, &document.snapshot()));
        assert_eq!(snapshot.as_str(), "originalx");
        drop(snapshot);
        assert!(document.compact_text());
        assert_eq!(document.snapshot().capacity(), document.text().len());
        assert_eq!(document.revision(), revision);
        assert_eq!(document.history_memory_bytes(), history);
        document
            .history(false, &Selection::caret(9), false)
            .unwrap();
        assert_eq!(document.text(), "original");
        document.history(true, &selection, false).unwrap();
        assert_eq!(document.text(), "originalx");
    }

    #[test]
    fn external_replacements_match_native_caret_and_selection_mapping() {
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
            value: String,
            start: usize,
            end: usize,
            whole: bool,
            states: std::collections::BTreeMap<String, State>,
        }
        let cases: std::collections::BTreeMap<String, Case> =
            serde_json::from_str(include_str!("../tests/data/editor-mapping-oracle.json")).unwrap();
        assert_eq!(cases.len(), 921);
        let mut mismatches = Vec::new();
        for (name, case) in cases {
            let before = &case.states["before"];
            let expected = &case.states["after"];
            let selection = Selection::new(
                before.start..before.end,
                if before.caret == before.start {
                    before.end
                } else {
                    before.start
                },
            )
            .with_caret(before.caret);
            let mut document = Document::new(case.initial, 65536).unwrap();
            let change = if case.whole {
                document.reload(case.value, selection)
            } else {
                document.replace_preserving_selection(case.start..case.end, case.value, selection)
            }
            .unwrap();
            assert_eq!(document.text(), expected.text, "{name}");
            let actual = &change.selection;
            if actual.caret != expected.caret || actual.range != (expected.start..expected.end) {
                mismatches.push(format!(
                    "{name}: got {} {}..{}, expected {} {}..{}",
                    actual.caret,
                    actual.range.start,
                    actual.range.end,
                    expected.caret,
                    expected.start,
                    expected.end,
                ));
            }
            let mut current = change.selection;
            for (redo, phase) in [(false, "reverse"), (true, "repeat")] {
                let Some(expected) = case.states.get(phase) else {
                    continue;
                };
                let change = if redo {
                    document.redo_selected(Some(&current))
                } else {
                    document.undo_selected(Some(&current))
                }
                .unwrap()
                .unwrap();
                assert_eq!(document.text(), expected.text, "{name} {phase}");
                if change.selection.caret != expected.caret
                    || change.selection.range != (expected.start..expected.end)
                {
                    mismatches.push(format!(
                        "{name} {phase}: got {} {}..{}, expected {} {}..{}",
                        change.selection.caret,
                        change.selection.range.start,
                        change.selection.range.end,
                        expected.caret,
                        expected.start,
                        expected.end
                    ));
                }
                current = change.selection;
            }
        }
        assert!(
            mismatches.is_empty(),
            "{} mismatches:\n{}",
            mismatches.len(),
            mismatches.join("\n")
        );
    }

    #[test]
    fn large_disjoint_reload_clamps_the_translated_line_and_keeps_only_changed_history() {
        let initial = "a\n".repeat(500_000);
        let replacement = "b\n".repeat(250_000);
        let mut document = Document::new(initial.clone(), 2 * 1024 * 1024).unwrap();
        let before = Selection::new(0..initial.len(), 0).with_caret(800_000);
        let change = document
            .reload(replacement.clone(), before.clone())
            .unwrap();
        assert_eq!(document.text(), replacement);
        assert_eq!(change.selection, Selection::new(0..replacement.len(), 0));
        assert!(document.history_memory_bytes() < 1_600_000);
        let undo = document.undo().unwrap().unwrap();
        assert_eq!(document.text(), initial);
        assert_eq!(undo.selection, before);
        assert_eq!(
            document.redo().unwrap().unwrap().selection,
            change.selection
        );
        assert_eq!(document.text(), replacement);
    }

    #[derive(serde::Deserialize)]
    struct UndoCase {
        initial: String,
        commands: Vec<String>,
        states: std::collections::BTreeMap<String, String>,
    }

    #[test]
    fn command_groups_match_all_native_rebased_undo_and_redo_states() {
        let cases: std::collections::BTreeMap<String, UndoCase> =
            serde_json::from_str(include_str!("../tests/data/undo-typing-oracle.json")).unwrap();
        assert_eq!(cases.len(), 16);
        for (name, case) in cases {
            let mut doc = Document::new(case.initial.clone(), 65536).unwrap();
            let mut selection = Selection::caret(doc.text().len());
            for command in case.commands {
                if let Some(text) = command.strip_prefix("T:") {
                    for character in text.chars() {
                        selection = doc
                            .replace_command(
                                selection.range.clone(),
                                character.to_string(),
                                selection.clone(),
                                Command::Typing,
                            )
                            .unwrap()
                            .selection;
                    }
                    continue;
                }
                let caret = if selection.anchor == selection.range.end {
                    selection.range.start
                } else {
                    selection.range.end
                };
                let previous = || {
                    doc.text()[..caret]
                        .char_indices()
                        .next_back()
                        .map_or(0, |(offset, _)| offset)
                };
                let next = || {
                    doc.text()[caret..]
                        .chars()
                        .next()
                        .map_or(caret, |character| caret + character.len_utf8())
                };
                let key = command.strip_prefix("K:").unwrap();
                let target = match key {
                    "EditorLeft" | "EditorLeftWithSelection" => Some(previous()),
                    "EditorRight" => Some(next()),
                    "EditorLineStart" => Some(
                        doc.text()[..caret]
                            .rfind('\n')
                            .map_or(0, |offset| offset + 1),
                    ),
                    "EditorLineEnd" => Some(
                        doc.text()[caret..]
                            .find('\n')
                            .map_or(doc.text().len(), |offset| caret + offset),
                    ),
                    "EditorUp" => Some(
                        doc.line_range(doc.row_for_offset(caret).saturating_sub(1))
                            .start,
                    ),
                    _ => None,
                };
                if let Some(target) = target {
                    doc.break_undo_group();
                    let anchor = if key.ends_with("WithSelection") {
                        selection.anchor
                    } else {
                        target
                    };
                    selection = Selection::new(target.min(anchor)..target.max(anchor), anchor);
                } else {
                    let (range, text, group) = match key {
                        "EditorEnter" => (selection.range.clone(), "\n".to_string(), None),
                        "EditorTab" => {
                            let start = doc.text()[..caret]
                                .rfind('\n')
                                .map_or(0, |offset| offset + 1);
                            let column = doc.text()[start..caret].chars().count();
                            (
                                selection.range.clone(),
                                " ".repeat(4 - column % 4),
                                Some(Command::Tab),
                            )
                        }
                        "EditorBackSpace" | "EditorDelete" => {
                            let range = if !selection.range.is_empty() {
                                selection.range.clone()
                            } else if key == "EditorBackSpace" {
                                previous()..caret
                            } else {
                                caret..next()
                            };
                            let group = if selection.range.is_empty()
                                && doc.text()[range.clone()].contains('\n')
                            {
                                None
                            } else {
                                Some(Command::Delete)
                            };
                            (range, String::new(), group)
                        }
                        _ => panic!("Unknown native editor command {key}"),
                    };
                    selection = if let Some(group) = group {
                        doc.replace_command(range, text, selection, group)
                    } else {
                        doc.replace(range, text, selection)
                    }
                    .unwrap()
                    .selection;
                }
            }
            assert_eq!(doc.text(), case.states["after"], "{name}: after");
            let mut index = 0;
            while doc.undo().unwrap().is_some() {
                index += 1;
                assert_eq!(
                    doc.text(),
                    case.states[&format!("undo{index}")],
                    "{name}: undo{index}"
                );
            }
            assert!(index > 0);
            assert!(
                !case.states.contains_key(&format!("undo{}", index + 1)),
                "{name}: incomplete undo"
            );
            let mut index = 0;
            while doc.redo().unwrap().is_some() {
                index += 1;
                assert_eq!(
                    doc.text(),
                    case.states[&format!("redo{index}")],
                    "{name}: redo{index}"
                );
            }
            assert!(
                !case.states.contains_key(&format!("redo{}", index + 1)),
                "{name}: incomplete redo"
            );
        }
    }

    #[test]
    fn grouped_typing_keeps_selection_boundaries_and_one_revision_for_history() {
        let mut doc = Document::new("prefix|old|suffix".into(), 65536).unwrap();
        let original = Selection::new(7..10, 10);
        let mut selection = original.clone();
        for character in "α😀xyz".chars() {
            selection = doc
                .replace_command(
                    selection.range.clone(),
                    character.to_string(),
                    selection,
                    Command::Typing,
                )
                .unwrap()
                .selection;
        }
        let revision = doc.revision();
        let undo = doc.undo().unwrap().unwrap();
        assert_eq!(doc.text(), "prefix|old|suffix");
        assert_eq!(undo.selection, original);
        assert_eq!(doc.revision(), revision + 1);
        let mut steps = Vec::new();
        undo.for_each_replacement(|range, inserted| steps.push((range, inserted)));
        assert_eq!(steps.len(), 5);
        assert_eq!(doc.redo().unwrap().unwrap().selection, selection);
        assert_eq!(doc.text(), "prefix|α😀xyz|suffix");
    }

    #[test]
    fn group_history_budget_failure_is_atomic_and_metadata_is_bounded() {
        let budget = Budget::new(8);
        let mut doc = Document::new("abcdef".into(), 4096).unwrap();
        doc.attach_budget(budget.reserve(6).unwrap()).unwrap();
        doc.replace_command(5..6, "".into(), Selection::caret(6), Command::Delete)
            .unwrap();
        doc.replace_command(4..5, "".into(), Selection::caret(5), Command::Delete)
            .unwrap();
        let other = budget.reserve(4).unwrap();
        let revision = doc.revision();
        assert_eq!(doc.undo().unwrap_err(), Error::Limit);
        assert_eq!(doc.text(), "abcd");
        assert_eq!(doc.revision(), revision);
        drop(other);
        doc.undo().unwrap();
        assert_eq!(doc.text(), "abcdef");
        let mut doc = Document::new(String::new(), 65536).unwrap();
        for index in 0..30000 {
            doc.replace_command(
                index..index,
                "x".into(),
                Selection::caret(index),
                Command::Typing,
            )
            .unwrap();
            assert!(doc.history_memory_bytes() <= 4 * 1024 * 1024);
        }
        eprintln!(
            "LONG_TYPING payload={} retained={}",
            doc.history_bytes(),
            doc.history_memory_bytes()
        );
        doc.undo().unwrap().unwrap();
        assert!(
            doc.text().is_empty(),
            "One undo must retain the complete typing group."
        );
    }

    #[test]
    fn long_groups_match_native_rebased_hashes_carets_and_single_undo_boundaries() {
        #[derive(serde::Deserialize)]
        struct State {
            sha256: String,
            bytes: usize,
            caret: usize,
            start: usize,
            end: usize,
        }
        #[derive(serde::Deserialize)]
        struct Case {
            initial: String,
            commands: Vec<String>,
            states: std::collections::BTreeMap<String, State>,
        }
        let cases: std::collections::BTreeMap<String, Case> =
            serde_json::from_str(include_str!("../tests/data/long-history-oracle.json")).unwrap();
        assert_eq!(cases.len(), 4);
        for (name, case) in cases {
            let initial = case
                .initial
                .strip_prefix("X:")
                .map_or_else(|| case.initial.clone(), |n| "x".repeat(n.parse().unwrap()));
            let mut doc = Document::new(initial, 65536).unwrap();
            let mut selection = Selection::caret(doc.text().len());
            for command in case.commands {
                if let Some(n) = command.strip_prefix("X:") {
                    for _ in 0..n.parse::<usize>().unwrap() {
                        selection = doc
                            .replace_command(
                                selection.range.clone(),
                                "x".into(),
                                selection,
                                Command::Typing,
                            )
                            .unwrap()
                            .selection;
                    }
                } else if let Some(position) = command.strip_prefix("S:") {
                    selection =
                        Selection::caret(position.split(',').next().unwrap().parse().unwrap());
                    doc.break_undo_group();
                } else if let Some(repeat) = command.strip_prefix("N:") {
                    let parts: Vec<_> = repeat.split(':').collect();
                    for _ in 0..parts[1].parse::<usize>().unwrap() {
                        for action in if parts[0] == "DeletePair" {
                            &[true, false][..]
                        } else if parts[0] == "EditorBackSpace" {
                            &[true][..]
                        } else {
                            &[false][..]
                        } {
                            let range = if *action {
                                selection.caret - 1..selection.caret
                            } else {
                                selection.caret..selection.caret + 1
                            };
                            selection = doc
                                .replace_command(range, String::new(), selection, Command::Delete)
                                .unwrap()
                                .selection;
                        }
                    }
                } else {
                    panic!("Unknown long history command: {command}");
                }
            }
            for (phase, redo) in [
                ("after", None),
                ("undo1", Some(false)),
                ("redo1", Some(true)),
            ] {
                if let Some(redo) = redo {
                    let Some(HistoryOutcome::Change(change)) =
                        doc.history(redo, &selection, false).unwrap()
                    else {
                        panic!("{name} {phase}: the native group uses one command")
                    };
                    selection = change.selection;
                }
                let expected = &case.states[phase];
                let hash: String = crate::editor_file::hash(doc.text())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                assert_eq!(hash, expected.sha256, "{name} {phase}");
                assert_eq!(doc.text().len(), expected.bytes);
                assert_eq!(
                    (selection.caret, selection.range.start, selection.range.end),
                    (expected.caret, expected.start, expected.end),
                    "{name} {phase}"
                );
            }
            eprintln!("NATIVE_LONG {name} retained={}", doc.history_memory_bytes());
        }
    }

    #[test]
    fn incremental_line_indices_and_maximum_width_match_full_scans_after_unicode_edits() {
        let mut document = Document::new("a\nαβ\n\n😀long\ntail\n".into(), 65536).unwrap();
        let mut seed = 31u64;
        for index in 0..2000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let boundaries: Vec<_> = document
                .text()
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(document.text().len()))
                .collect();
            let first = boundaries[(seed as usize >> 4) % boundaries.len()];
            let last = boundaries[(seed as usize >> 20) % boundaries.len()];
            let range = first.min(last)..first.max(last);
            let value = ["", "x", "\n", "α\n😀", "\n\n", "longer text\n", "a\nb\nc"][index % 7];
            document
                .replace(range.clone(), value.into(), Selection::caret(range.start))
                .unwrap();
            let expected: Vec<u32> = std::iter::once(0)
                .chain(
                    document
                        .text()
                        .bytes()
                        .enumerate()
                        .filter_map(|(i, b)| (b == b'\n').then_some((i + 1) as u32)),
                )
                .collect();
            assert_eq!(document.line_starts(), expected, "edit {index}");
            assert_eq!(
                document.max_columns(),
                document.text().split('\n').map(str::len).max().unwrap()
            );
            assert!(document.max_column_rows > 0);
            if index % 17 == 0 {
                document.undo().unwrap();
                document.redo().unwrap();
            }
        }
    }

    #[test]
    fn moving_large_history_groups_reserves_container_capacity_within_the_budget() {
        let overhead = 4 * std::mem::size_of::<HistoryGroup>() + std::mem::size_of::<Edit>();
        let old = "x".repeat(2 * 1024 * 1024);
        let new = "y".repeat(HISTORY_LIMIT - overhead - 1 - old.len());
        let mut doc = Document::new(old.clone(), old.len()).unwrap();
        doc.replace(0..old.len(), new.clone(), Selection::caret(0))
            .unwrap();
        assert!(doc.history_memory_bytes() <= HISTORY_LIMIT);
        let bytes = doc.history_bytes();
        for _ in 0..32 {
            doc.undo().unwrap().unwrap();
            assert_eq!(doc.text(), old);
            assert!(doc.history_memory_bytes() <= HISTORY_LIMIT);
            doc.redo().unwrap().unwrap();
            assert_eq!(doc.text(), new);
            assert!(doc.history_memory_bytes() <= HISTORY_LIMIT);
            assert_eq!(doc.history_bytes(), bytes);
        }
    }

    #[test]
    fn grouped_changes_preserve_unchanged_selection_in_all_views_and_undo_once() {
        use crate::diff_edit::Modification;
        let original = "α\none\nmiddle\nsecond\nω";
        let mut doc = Document::new(original.into(), 1024).unwrap();
        let first = original.find("one").unwrap();
        let second = original.find("second").unwrap();
        let middle = original.find("middle").unwrap();
        let selection = Selection::new(middle..middle + 6, middle);
        let other = Selection::caret(original.find('ω').unwrap());
        let change = doc
            .replace_batch(
                vec![
                    Modification {
                        range: first..first + 3,
                        text: "long α".into(),
                    },
                    Modification {
                        range: second..second + 6,
                        text: "x".into(),
                    },
                ],
                selection.clone(),
            )
            .unwrap()
            .unwrap();
        let expected = "α\nlong α\nmiddle\nx\nω";
        assert_eq!(doc.text(), expected);
        let new_middle = expected.find("middle").unwrap();
        assert_eq!(change.selection.range, new_middle..new_middle + 6);
        let mapped_other = change.map_selection(&other, doc.text());
        assert_eq!(mapped_other.range.start, expected.find('ω').unwrap());
        let undo = doc.undo().unwrap().unwrap();
        assert_eq!(doc.text(), original);
        assert_eq!(undo.selection, selection);
        assert_eq!(undo.map_selection(&mapped_other, doc.text()), other);
        let redo = doc.redo().unwrap().unwrap();
        assert_eq!(doc.text(), expected);
        assert_eq!(redo.selection, change.selection);
        assert_eq!(redo.map_selection(&other, doc.text()), mapped_other);
        assert!(doc.redo().unwrap().is_none());
        doc.undo().unwrap();
        assert!(doc.undo().unwrap().is_none());
    }

    #[test]
    fn grouped_change_validation_and_budget_fail_before_mutation() {
        use crate::diff_edit::Modification;
        let budget = Budget::new(8);
        let mut doc = Document::new("α\nb".into(), 20).unwrap();
        doc.attach_budget(budget.reserve(4).unwrap()).unwrap();
        for edits in [
            vec![
                Modification {
                    range: 0..2,
                    text: "x".into(),
                },
                Modification {
                    range: 3..9,
                    text: "y".into(),
                },
            ],
            vec![
                Modification {
                    range: 0..2,
                    text: "x".into(),
                },
                Modification {
                    range: 1..3,
                    text: "y".into(),
                },
            ],
            vec![Modification {
                range: 1..2,
                text: "x".into(),
            }],
        ] {
            assert!(matches!(
                doc.replace_batch(edits, Selection::caret(0)),
                Err(Error::InvalidRange)
            ));
            assert_eq!(doc.text(), "α\nb");
            assert_eq!(doc.revision(), 0);
        }
        let result = doc.replace_batch(
            vec![Modification {
                range: 0..2,
                text: "too much text".into(),
            }],
            Selection::caret(0),
        );
        assert!(matches!(result, Err(Error::Limit)));
        assert_eq!(doc.text(), "α\nb");
        assert!(doc.undo().unwrap().is_none());
        assert_eq!(doc.history_bytes(), 0);
    }

    #[test]
    fn grouped_history_retains_changed_chunks_without_the_unchanged_megabyte() {
        use crate::diff_edit::Modification;
        let original = format!("a\n{}\nb", "x".repeat(1024 * 1024));
        let mut doc = Document::new(original.clone(), 2 * 1024 * 1024).unwrap();
        let snapshot = doc.snapshot();
        let end = original.len();
        doc.replace_batch(
            vec![
                Modification {
                    range: 0..1,
                    text: "long a".into(),
                },
                Modification {
                    range: end - 1..end,
                    text: "B".into(),
                },
            ],
            Selection::caret(5000),
        )
        .unwrap();
        assert_eq!(snapshot.as_str(), original);
        assert!(doc.history_bytes() < 256);
        assert!(doc.text().starts_with("long a\n"));
        assert!(doc.text().ends_with("\nB"));
        doc.undo().unwrap();
        assert_eq!(doc.text(), original);
        doc.redo().unwrap();
        assert!(doc.text().starts_with("long a\n"));
        assert!(doc.history_bytes() < 256);
    }

    #[test]
    fn grouped_undo_budget_failure_keeps_every_chunk_and_history() {
        use crate::diff_edit::Modification;
        let budget = Budget::new(20);
        let mut doc = Document::new("aaaa--bbbb".into(), 20).unwrap();
        doc.attach_budget(budget.reserve(10).unwrap()).unwrap();
        doc.replace_batch(
            vec![
                Modification {
                    range: 0..4,
                    text: String::new(),
                },
                Modification {
                    range: 6..10,
                    text: String::new(),
                },
            ],
            Selection::caret(5),
        )
        .unwrap();
        let history = doc.history_bytes();
        let other = budget.reserve(15).unwrap();
        assert!(matches!(doc.undo(), Err(Error::Limit)));
        assert_eq!(doc.text(), "--");
        assert_eq!(doc.history_bytes(), history);
        drop(other);
        doc.undo().unwrap();
        assert_eq!(doc.text(), "aaaa--bbbb");
    }

    #[test]
    fn grouped_edit_budget_uses_final_size_and_empty_group_has_no_history() {
        use crate::diff_edit::Modification;
        let mut doc = Document::new("abcd".into(), 4).unwrap();
        assert!(
            doc.replace_batch(Vec::new(), Selection::caret(0))
                .unwrap()
                .is_none()
        );
        doc.replace_batch(
            vec![
                Modification {
                    range: 0..0,
                    text: "XY".into(),
                },
                Modification {
                    range: 2..4,
                    text: String::new(),
                },
            ],
            Selection::caret(4),
        )
        .unwrap();
        assert_eq!(doc.text(), "XYab");
        doc.undo().unwrap();
        assert_eq!(doc.text(), "abcd");
    }

    #[test]
    fn diff_selection_includes_end_line_and_virtual_eof_anchor() {
        let doc = Document::new("a\nb\n".into(), 32).unwrap();
        assert_eq!(doc.selected_lines(&Selection::caret(0)), 0..1);
        assert_eq!(doc.selected_lines(&Selection::new(0..2, 0)), 0..2);
        assert_eq!(doc.selected_lines(&Selection::caret(4)), 2..4);
        assert_eq!(doc.selected_lines(&Selection::new(0..4, 0)), 0..4);
        let empty = Document::new(String::new(), 32).unwrap();
        assert_eq!(empty.selected_lines(&Selection::caret(0)), 0..2);
    }

    #[test]
    fn diff_replacement_keeps_selection_and_one_shared_undo_step() {
        let mut doc = Document::new("α\nold\nβ".into(), 100).unwrap();
        let selection = Selection::new(7..9, 7);
        let change = doc
            .replace_preserving_selection(3..6, "newer".into(), selection.clone())
            .unwrap();
        assert_eq!(doc.text(), "α\nnewer\nβ");
        assert_eq!(change.selection, Selection::new(9..11, 9));
        assert!(!change.reload);
        let undo = doc.undo().unwrap().unwrap();
        assert_eq!(doc.text(), "α\nold\nβ");
        assert_eq!(undo.selection, selection);
        assert!(!undo.reload);
        assert_eq!(doc.redo().unwrap().unwrap().selection, change.selection);
        assert_eq!(doc.text(), "α\nnewer\nβ");
    }

    #[test]
    fn shared_views_use_one_text_index_history_and_budget_lease() {
        let budget = Budget::new(16);
        let mut state = Document::new("α\nβ".into(), 16).unwrap();
        state.attach_budget(budget.reserve(5).unwrap()).unwrap();
        let first = Rc::new(RefCell::new(state));
        let second = first.clone();
        assert!(Rc::ptr_eq(&first, &second));
        first
            .borrow_mut()
            .replace(2..2, "x".into(), Selection::caret(2))
            .unwrap();
        assert_eq!(second.borrow().text(), "αx\nβ");
        assert_eq!(second.borrow().line_starts(), &[0, 4]);
        assert_eq!(second.borrow().history_bytes(), 1);
        second.borrow_mut().undo().unwrap();
        assert_eq!(first.borrow().text(), "α\nβ");
        first.borrow_mut().redo().unwrap();
        assert_eq!(second.borrow().text(), "αx\nβ");
        drop(first);
        assert!(budget.reserve(11).is_none());
        drop(second);
        assert!(budget.reserve(16).is_some());
    }

    #[test]
    fn undo_limit_failure_preserves_text_history_and_selection() {
        let budget = Budget::new(8);
        let mut document = Document::new("abcdef".into(), 8).unwrap();
        document.attach_budget(budget.reserve(6).unwrap()).unwrap();
        document
            .replace(1..6, "".into(), Selection::new(1..6, 1))
            .unwrap();
        let occupied = budget.reserve(7).unwrap();
        assert_eq!(document.undo().unwrap_err(), Error::Limit);
        assert_eq!(document.text(), "a");
        assert_eq!(document.history_bytes(), 5);
        drop(occupied);
        let undo = document.undo().unwrap().unwrap();
        assert_eq!(undo.selection, Selection::new(1..6, 1));
        assert_eq!(document.text(), "abcdef");
    }

    #[test]
    fn selection_only_history_preserves_revision_storage_budget_and_stacks() {
        let budget = Budget::new(8);
        let mut document = Document::new("abcdef".into(), 8).unwrap();
        document.attach_budget(budget.reserve(6).unwrap()).unwrap();
        document
            .replace(1..6, "".into(), Selection::new(1..6, 1))
            .unwrap();
        let occupied = budget.reserve(7).unwrap();
        let before = document.snapshot();
        let revision = document.revision();
        let bytes = document.history_memory_bytes();
        let target = match document
            .history(false, &Selection::caret(0), false)
            .unwrap()
            .unwrap()
        {
            HistoryOutcome::Selection(selection) => selection,
            _ => panic!("The first undo must restore the caret."),
        };
        assert_eq!(target, Selection::caret(1));
        assert_eq!(document.revision(), revision);
        assert!(Arc::ptr_eq(&before, &document.snapshot()));
        assert_eq!(document.history_memory_bytes(), bytes);
        assert_eq!(
            document.history(false, &target, false).unwrap_err(),
            Error::Limit
        );
        assert_eq!(document.revision(), revision);
        drop(occupied);
        assert!(matches!(
            document.history(false, &target, false).unwrap(),
            Some(HistoryOutcome::Change(_))
        ));
        assert_eq!(document.text(), "abcdef");
        assert!(matches!(
            document.history(true, &Selection::caret(0), false).unwrap(),
            Some(HistoryOutcome::Selection(_))
        ));
        assert_eq!(document.text(), "abcdef");
        assert!(matches!(
            document.history(true, &Selection::caret(0), true).unwrap(),
            Some(HistoryOutcome::Change(_))
        ));
        assert_eq!(document.text(), "a");
    }

    #[test]
    fn foreign_diff_editor_history_matches_native_positions_and_selections() {
        #[derive(serde::Deserialize)]
        struct State {
            text: String,
            caret: usize,
            start: usize,
            end: usize,
        }
        let cases: std::collections::BTreeMap<String, std::collections::BTreeMap<String, State>> =
            serde_json::from_str(include_str!("../tests/data/diff-history-oracle.json")).unwrap();
        let selection = |state: &State| {
            Selection::new(state.start..state.end, state.start).with_caret(state.caret)
        };
        let check = |document: &Document, actual: &Selection, state: &State, label: &str| {
            assert_eq!(document.text(), state.text, "{label}");
            assert_eq!(
                (actual.caret, actual.range.start, actual.range.end),
                (state.caret, state.start, state.end),
                "{label}"
            );
        };
        let first = &cases["left-apply-right-undo"];
        let mut document = Document::new(first["before"].text.clone(), 65536).unwrap();
        let start = document.text().find("memory").unwrap();
        let end = start + "memory β\n".len();
        let change = document
            .replace_batch_in_context(
                vec![crate::diff_edit::Modification {
                    range: start..end,
                    text: "disk α\n".into(),
                }],
                selection(&first["before"]),
                false,
            )
            .unwrap()
            .unwrap();
        check(
            &document,
            &change.selection,
            &first["after"],
            "after foreign write",
        );
        assert!(document.history_selection(false).is_none());
        for (redo, before, phase) in [(false, "moved", "undo1"), (true, "redo-moved", "redo1")] {
            let Some(HistoryOutcome::Change(change)) = document
                .history(redo, &selection(&first[before]), false)
                .unwrap()
            else {
                panic!("A foreign editor state cannot restore the target caret.")
            };
            check(&document, &change.selection, &first[phase], phase);
        }
        for index in 0..7 {
            let name = format!("mapped-position-{index}");
            let states = &cases[&name];
            let Some(HistoryOutcome::Change(undo)) = document
                .history(false, &selection(&states["moved"]), false)
                .unwrap()
            else {
                panic!("Undo restored a foreign editor state.")
            };
            check(
                &document,
                &undo.selection,
                &states["undo"],
                &format!("{name} undo"),
            );
            let Some(HistoryOutcome::Change(redo)) =
                document.history(true, &undo.selection, false).unwrap()
            else {
                panic!("Redo restored a foreign editor state.")
            };
            check(
                &document,
                &redo.selection,
                &states["redo"],
                &format!("{name} redo"),
            );
        }
    }

    #[test]
    fn minimized_replacements_do_not_retain_common_prefix_capacity() {
        let original = format!("{}a", "x".repeat(500_000));
        let mut document = Document::new(original.clone(), 600_000).unwrap();
        let value = format!("{}b", "x".repeat(500_000));
        document
            .replace_preserving_selection(0..original.len(), value, Selection::caret(0))
            .unwrap();
        assert!(document.history_memory_bytes() < 1024);
        assert_eq!(document.history_bytes(), 2);
        document.undo().unwrap();
        assert_eq!(document.text(), original);
    }

    #[test]
    fn reload_retains_delta_undo_and_maps_unicode_positions_for_other_views() {
        let mut document = Document::new("before αβγ after".into(), 1024).unwrap();
        let before = Selection::caret("before ".len());
        let change = document
            .reload("// new\nbefore αβγ after".into(), before.clone())
            .unwrap();
        let expected = Selection::caret("// new\nbefore ".len());
        assert_eq!(change.selection, expected);
        assert_eq!(change.map_selection(&before, document.text()), expected);
        assert_eq!(document.history_bytes(), "// new\n".len());
        let undo = document.undo().unwrap().unwrap();
        assert!(undo.reload);
        assert_eq!(undo.selection, before);
        assert_eq!(document.text(), "before αβγ after");
        assert_eq!(document.redo().unwrap().unwrap().selection, expected);
        assert_eq!(document.line_range(1), 7..document.text().len());
    }

    #[test]
    fn invalid_utf8_ranges_and_limits_leave_document_unchanged() {
        let mut document = Document::new("αβ".into(), 4).unwrap();
        let revision = document.revision();
        assert_eq!(
            document
                .replace(1..2, "x".into(), Selection::caret(0))
                .unwrap_err(),
            Error::InvalidRange
        );
        assert_eq!(
            document
                .replace(0..0, "x".into(), Selection::caret(0))
                .unwrap_err(),
            Error::Limit
        );
        assert_eq!(document.text(), "αβ");
        assert_eq!(document.revision(), revision);
        assert_eq!(document.history_bytes(), 0);
    }

    #[test]
    fn worker_snapshots_share_storage_and_remain_immutable_after_edits() {
        let mut document = Document::new("original α".into(), 1024).unwrap();
        let first = document.snapshot();
        let second = document.snapshot();
        assert!(Arc::ptr_eq(&first, &second));
        document
            .replace(0..8, "new".into(), Selection::caret(0))
            .unwrap();
        assert_eq!(first.as_str(), "original α");
        assert_eq!(document.text(), "new α");
        assert!(!Arc::ptr_eq(&first, &document.snapshot()));
        document.undo().unwrap();
        assert_eq!(document.text(), "original α");
        assert_eq!(first.as_str(), "original α");
    }

    #[test]
    fn history_limits_and_new_edits_drop_redo_without_retaining_old_snapshots() {
        let mut document = Document::new(String::new(), 4096).unwrap();
        for position in 0..600 {
            document
                .replace(position..position, "x".into(), Selection::caret(position))
                .unwrap();
        }
        let mut count = 0;
        while document.undo().unwrap().is_some() {
            count += 1;
        }
        assert_eq!(count, 512);
        document
            .replace(0..0, "new".into(), Selection::caret(0))
            .unwrap();
        assert!(document.redo().unwrap().is_none());
        assert_eq!(document.history_bytes(), 3);
        let mut document = Document::new("a".repeat(2 * 1024 * 1024), 2 * 1024 * 1024).unwrap();
        document
            .replace(
                0..2 * 1024 * 1024,
                "b".repeat(2 * 1024 * 1024),
                Selection::caret(0),
            )
            .unwrap();
        document
            .replace(0..1, "c".into(), Selection::caret(0))
            .unwrap();
        assert_eq!(document.history_bytes(), 2);
        assert!(document.undo().unwrap().is_some());
        assert!(document.undo().unwrap().is_none());
    }
}
