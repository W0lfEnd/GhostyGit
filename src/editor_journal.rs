use crate::{
    editor_code::{back, get, put},
    editor_document::Selection,
};
use std::ops::Range;

fn signed(value: isize) -> usize {
    ((value << 1) ^ (value >> (isize::BITS - 1))) as usize
}
fn unsigned(value: usize) -> isize {
    (value >> 1) as isize ^ -((value & 1) as isize)
}
fn scalar(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some() && chars.next().is_none()
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Insert {
        start: usize,
        old: usize,
        new: usize,
    },
    Delete {
        start: usize,
        removed: usize,
    },
    Mixed,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Clone)]
    struct Event {
        start: usize,
        old: String,
        new: String,
    }
    fn build(initial: &str, events: &[Event]) -> (Journal, String) {
        let first = &events[0];
        let mut journal = Journal::new(
            first.start,
            first.old.clone(),
            first.new.clone(),
            Selection::caret(first.start),
            Selection::caret(first.start + first.new.len()),
        );
        let mut text = initial.to_owned();
        for (i, event) in events.iter().enumerate() {
            assert_eq!(&text[event.start..event.start + event.old.len()], event.old);
            text.replace_range(event.start..event.start + event.old.len(), &event.new);
            if i > 0 {
                journal.push(
                    event.start,
                    &event.old,
                    &event.new,
                    Selection::caret(event.start + event.new.len()),
                );
            }
        }
        (journal, text)
    }
    fn check(initial: &str, events: &[Event]) {
        let (journal, after) = build(initial, events);
        for (inverse, before, after) in [
            (false, initial, after.as_str()),
            (true, after.as_str(), initial),
        ] {
            let (range, inserted) = journal.bounds(inverse);
            assert!(range.end <= before.len());
            assert_eq!(&before[..range.start], &after[..range.start]);
            assert_eq!(&before[range.end..], &after[range.start + inserted..]);
        }
        let mut actual = initial.to_owned();
        journal.apply(&mut actual, false);
        assert_eq!(actual, after);
        journal.apply(&mut actual, true);
        assert_eq!(actual, initial);
        let mut actual = Vec::new();
        journal.for_each(false, |range, inserted| {
            actual.push((range.start, range.len(), inserted))
        });
        assert_eq!(
            actual,
            events
                .iter()
                .map(|e| (e.start, e.old.len(), e.new.len()))
                .collect::<Vec<_>>()
        );
        actual.clear();
        journal.for_each(true, |range, inserted| {
            actual.push((range.start, range.len(), inserted))
        });
        assert_eq!(
            actual,
            events
                .iter()
                .rev()
                .map(|e| (e.start, e.new.len(), e.old.len()))
                .collect::<Vec<_>>()
        );
        let mut size = initial.len();
        let mut peak = size;
        for event in events {
            size = size - event.old.len() + event.new.len();
            peak = peak.max(size);
        }
        assert_eq!(journal.peak_size(initial.len(), false), peak);
        assert_eq!(journal.peak_size(after.len(), true), peak);
    }
    #[test]
    fn frame_boundaries_unicode_variable_widths_and_mixed_replacements_replay_exact_events() {
        let text = "aα😀".repeat(80);
        let mut events = Vec::new();
        let mut start = 3;
        for character in text.chars() {
            let new = character.to_string();
            events.push(Event {
                start,
                old: String::new(),
                new: new.clone(),
            });
            start += new.len();
        }
        check("pre|suffix", &events);
        let mut events = Vec::new();
        let mut remaining = text.clone();
        while let Some(character) = remaining.chars().next_back() {
            let start = remaining.len() - character.len_utf8();
            let old = remaining[start..].to_owned();
            remaining.truncate(start);
            events.push(Event {
                start,
                old,
                new: String::new(),
            });
        }
        check(&text, &events);
        let events: Vec<_> = text
            .chars()
            .map(|c| Event {
                start: 0,
                old: c.to_string(),
                new: String::new(),
            })
            .collect();
        check(&text, &events);
        let mut seed = 23u64;
        for _ in 0..64 {
            let initial = "prefix|aα😀b́γ|suffix";
            let mut text = initial.to_owned();
            let mut events = Vec::new();
            for _ in 0..128 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let indices: Vec<_> = text
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain(std::iter::once(text.len()))
                    .collect();
                let a = (seed as usize >> 5) % indices.len();
                let b = (a + ((seed >> 32) as usize % 4)).min(indices.len() - 1);
                let start = indices[a];
                let end = indices[b];
                let new = ["", "x", "α", "😀", "ab", " \t "][seed as usize % 6].to_owned();
                let old = text[start..end].to_owned();
                text.replace_range(start..end, &new);
                events.push(Event { start, old, new });
            }
            check(initial, &events);
        }
    }
    #[test]
    fn adjacent_deletions_preserve_both_sides_and_multicodepoint_chunks() {
        let initial = "left|áα😀xy|right";
        let mut text = initial.to_owned();
        let mut events = Vec::new();
        let mut point = "left|áα".len();
        for (left, bytes) in [(true, 2), (false, 4), (true, 3), (false, 1), (false, 1)] {
            let start = if left { point - bytes } else { point };
            let old = text[start..start + bytes].to_owned();
            text.replace_range(start..start + bytes, "");
            events.push(Event {
                start,
                old,
                new: String::new(),
            });
            point = start;
        }
        check(initial, &events);
        let mut events = vec![Event {
            start: 1,
            old: "OLD".into(),
            new: "α".into(),
        }];
        let mut start = 3;
        for _ in 0..200 {
            events.push(Event {
                start,
                old: String::new(),
                new: "    ".into(),
            });
            start += 4;
        }
        check("pOLDs", &events);
    }
    #[test]
    fn a_full_file_of_scalar_edits_uses_payload_and_a_single_small_frame() {
        let text = "aα😀".repeat((2 * 1024 * 1024) / 7);
        let mut chars = text.chars();
        let first = chars.next().unwrap().to_string();
        let mut journal = Journal::new(
            0,
            String::new(),
            first.clone(),
            Selection::caret(0),
            Selection::caret(first.len()),
        );
        let mut start = first.len();
        for character in chars {
            let value = character.to_string();
            journal.push(start, "", &value, Selection::caret(start + value.len()));
            start += value.len();
        }
        assert!(journal.code.len() < 16);
        assert!(journal.heap_bytes() < 2 * 1024 * 1024 + 1024);
        let mut actual = String::new();
        journal.apply(&mut actual, false);
        assert_eq!(actual, text);
        journal.apply(&mut actual, true);
        assert!(actual.is_empty());
        eprintln!(
            "FULL_FILE_TYPING events={} payload={} retained={} frames_bytes={}",
            journal.count,
            journal.bytes(),
            journal.heap_bytes(),
            journal.code.len()
        );
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Tail {
    code_start: usize,
    delta: isize,
    old: usize,
    new: usize,
    stride: isize,
    count: usize,
    kind: usize,
}

// A frame retains a repeated shape. Scalar frames infer UTF-8 widths from payload.
// Code integers decode in both directions, so replay needs no array of step objects.
#[derive(Clone, Debug)]
pub(crate) struct Journal {
    code: Vec<u8>,
    data: String,
    tail: Tail,
    kind: Kind,
    count: usize,
    last_start: usize,
    last_new: usize,
    delta: isize,
    peak: isize,
    before: Selection,
    after: Selection,
}

impl Journal {
    pub fn new(
        start: usize,
        old: String,
        new: String,
        before: Selection,
        after: Selection,
    ) -> Self {
        let mut journal = Self {
            code: Vec::new(),
            data: String::new(),
            tail: Tail::default(),
            kind: Kind::Mixed,
            count: 0,
            last_start: 0,
            last_new: 0,
            delta: 0,
            peak: 0,
            before,
            after,
        };
        journal.record(start, old.len(), new.len(), scalar(&old), scalar(&new));
        journal.data = if old.is_empty() {
            new
        } else {
            let mut data = old;
            data.push_str(&new);
            data
        };
        journal
    }
    pub fn push(&mut self, start: usize, old: &str, new: &str, after: Selection) {
        self.record(start, old.len(), new.len(), scalar(old), scalar(new));
        self.data.push_str(old);
        self.data.push_str(new);
        self.after = after;
    }
    fn record(&mut self, start: usize, old: usize, new: usize, old_scalar: bool, new_scalar: bool) {
        self.kind = if self.count == 0 {
            if new == 0 && old > 0 {
                Kind::Delete {
                    start,
                    removed: old,
                }
            } else {
                Kind::Insert { start, old, new }
            }
        } else {
            match self.kind {
                Kind::Insert {
                    start: base,
                    old: initial,
                    new: total,
                } if old == 0 && start == base + total => Kind::Insert {
                    start: base,
                    old: initial,
                    new: total + new,
                },
                Kind::Delete {
                    start: base,
                    removed,
                } if new == 0 && start == base => Kind::Delete {
                    start: base,
                    removed: removed + old,
                },
                Kind::Delete {
                    start: base,
                    removed,
                } if new == 0 && start + old == base => Kind::Delete {
                    start,
                    removed: removed + old,
                },
                _ => Kind::Mixed,
            }
        };
        let delta = start as isize - self.last_start as isize;
        let tail = &mut self.tail;
        let append = tail.count > 0
            && match tail.kind {
                0 => {
                    tail.old == old && tail.new == new && (tail.count == 1 || tail.stride == delta)
                }
                1 => old == 0 && new_scalar && start == self.last_start + self.last_new,
                2 | 3 => {
                    new == 0
                        && old_scalar
                        && (delta == 0 && (tail.kind == 2 || tail.count == 1)
                            || delta == -(old as isize) && (tail.kind == 3 || tail.count == 1))
                }
                _ => unreachable!(),
            };
        if append {
            if tail.kind == 0 && tail.count == 1 {
                tail.stride = delta;
            }
            if matches!(tail.kind, 2 | 3) && tail.count == 1 {
                tail.kind = if delta < 0 { 3 } else { 2 };
            }
            tail.count += 1;
            self.code.truncate(tail.code_start);
        } else {
            let kind = if old == 0 && new_scalar {
                1
            } else if new == 0 && old_scalar {
                2
            } else {
                0
            };
            *tail = Tail {
                code_start: self.code.len(),
                delta,
                old: if kind == 0 { old } else { 0 },
                new: if kind == 0 { new } else { 0 },
                stride: 0,
                count: 1,
                kind,
            };
        }
        put(&mut self.code, signed(tail.delta));
        put(&mut self.code, tail.old);
        put(&mut self.code, tail.new);
        put(&mut self.code, signed(tail.stride));
        put(&mut self.code, tail.count * 4 + tail.kind);
        self.last_start = start;
        self.last_new = new;
        self.count += 1;
        self.delta += new as isize - old as isize;
        self.peak = self.peak.max(self.delta);
    }
    pub fn before(&self) -> &Selection {
        &self.before
    }
    pub fn after(&self) -> &Selection {
        &self.after
    }
    pub fn bytes(&self) -> usize {
        self.data.len()
    }
    pub fn delta(&self) -> isize {
        self.delta
    }
    pub fn heap_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + 2 * std::mem::size_of::<usize>()
            + self.code.capacity()
            + self.data.capacity()
    }
    pub fn peak_size(&self, size: usize, inverse: bool) -> usize {
        size.checked_add_signed(self.peak - if inverse { self.delta } else { 0 })
            .unwrap()
    }
    fn entries(&self, inverse: bool, mut visit: impl FnMut(usize, &str, &str, bool)) {
        let mut code = if inverse { self.code.len() } else { 0 };
        let mut data = if inverse { self.data.len() } else { 0 };
        let mut start = if inverse { self.last_start } else { 0 };
        while if inverse {
            code > 0
        } else {
            code < self.code.len()
        } {
            let (delta, old, new, stride, tag) = if inverse {
                let tag = back(&self.code, &mut code);
                let stride = unsigned(back(&self.code, &mut code));
                let new = back(&self.code, &mut code);
                let old = back(&self.code, &mut code);
                let delta = unsigned(back(&self.code, &mut code));
                (delta, old, new, stride, tag)
            } else {
                (
                    unsigned(get(&self.code, &mut code)),
                    get(&self.code, &mut code),
                    get(&self.code, &mut code),
                    unsigned(get(&self.code, &mut code)),
                    get(&self.code, &mut code),
                )
            };
            let kind = tag & 3;
            let count = tag >> 2;
            if !inverse {
                start = start.checked_add_signed(delta).unwrap();
            }
            let mut previous_new = 0;
            for index in 0..count {
                let (old, new) = match kind {
                    0 => (old, new),
                    1 => (
                        0,
                        if inverse {
                            self.data[..data].chars().next_back().unwrap().len_utf8()
                        } else {
                            self.data[data..].chars().next().unwrap().len_utf8()
                        },
                    ),
                    2 | 3 => (
                        if inverse {
                            self.data[..data].chars().next_back().unwrap().len_utf8()
                        } else {
                            self.data[data..].chars().next().unwrap().len_utf8()
                        },
                        0,
                    ),
                    _ => unreachable!(),
                };
                if !inverse && index > 0 {
                    start = match kind {
                        0 => start.checked_add_signed(stride).unwrap(),
                        1 => start + previous_new,
                        2 => start,
                        3 => start - old,
                        _ => unreachable!(),
                    };
                }
                let first = if inverse {
                    index + 1 == count
                } else {
                    index == 0
                };
                let left = if first {
                    delta < 0
                } else {
                    kind == 3 || kind == 0 && stride < 0
                };
                let (old_text, new_text) = if inverse {
                    data -= new;
                    let new_text = &self.data[data..data + new];
                    data -= old;
                    (&self.data[data..data + old], new_text)
                } else {
                    let old_text = &self.data[data..data + old];
                    data += old;
                    let new_text = &self.data[data..data + new];
                    data += new;
                    (old_text, new_text)
                };
                visit(start, old_text, new_text, left);
                if inverse && !first {
                    start = match kind {
                        0 => start.checked_add_signed(-stride).unwrap(),
                        1 => start - self.data[..data].chars().next_back().unwrap().len_utf8(),
                        2 => start,
                        3 => start + old,
                        _ => unreachable!(),
                    };
                }
                previous_new = new;
            }
            if inverse {
                start = start.checked_add_signed(-delta).unwrap();
            }
        }
        debug_assert_eq!(data, if inverse { 0 } else { self.data.len() });
    }
    pub fn for_each(&self, inverse: bool, mut visit: impl FnMut(Range<usize>, usize)) {
        self.entries(inverse, |start, old, new, _| {
            let (removed, inserted) = if inverse {
                (new.len(), old.len())
            } else {
                (old.len(), new.len())
            };
            visit(start..start + removed, inserted);
        });
    }
    pub fn bounds(&self, inverse: bool) -> (Range<usize>, usize) {
        match self.kind {
            Kind::Insert { start, old, new } => {
                if inverse {
                    (start..start + new, old)
                } else {
                    (start..start + old, new)
                }
            }
            Kind::Delete { start, removed } => {
                if inverse {
                    (start..start, removed)
                } else {
                    (start..start + removed, 0)
                }
            }
            Kind::Mixed => {
                let mut start = usize::MAX;
                let mut end = 0;
                let mut delta = 0isize;
                self.for_each(inverse, |range, inserted| {
                    start = start.min(range.start);
                    end = end.max((range.end as isize - delta).max(0) as usize);
                    delta += inserted as isize - range.len() as isize;
                });
                (start..end, (end - start).checked_add_signed(delta).unwrap())
            }
        }
    }
    pub fn apply(&self, text: &mut String, inverse: bool) {
        match self.kind {
            Kind::Insert { start, old, new } => {
                if inverse {
                    text.replace_range(start..start + new, &self.data[..old]);
                } else {
                    text.replace_range(start..start + old, &self.data[old..]);
                }
            }
            Kind::Delete { start, removed } => {
                if inverse {
                    let mut old = String::with_capacity(removed);
                    self.entries(true, |_, value, _, left| {
                        if left {
                            old.push_str(value)
                        }
                    });
                    self.entries(false, |_, value, _, left| {
                        if !left {
                            old.push_str(value)
                        }
                    });
                    debug_assert_eq!(old.len(), removed);
                    text.insert_str(start, &old);
                } else {
                    text.replace_range(start..start + removed, "");
                }
            }
            Kind::Mixed => self.entries(inverse, |start, old, new, _| {
                let (removed, inserted) = if inverse {
                    (new.len(), old)
                } else {
                    (old.len(), new)
                };
                text.replace_range(start..start + removed, inserted);
            }),
        }
    }
}
