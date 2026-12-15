use crate::diff::{CHANGED_LINE_COLOR, Document, RowKind};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub start: [usize; 2],
    pub end: [usize; 2],
}
impl Block {
    pub fn selected(&self, side: usize, lines: &Range<usize>) -> bool {
        if self.start[side] == self.end[side] {
            lines.contains(&self.start[side])
        } else {
            self.start[side] < lines.end && lines.start < self.end[side]
        }
    }
    pub fn lines(&self, side: usize) -> Range<usize> {
        self.start[side]..self.end[side]
    }
    pub fn kind(&self) -> RowKind {
        if self.start[0] == self.end[0] {
            RowKind::Added
        } else if self.start[1] == self.end[1] {
            RowKind::Removed
        } else {
            RowKind::Changed
        }
    }
    pub fn color(&self) -> u32 {
        match self.kind() {
            RowKind::Added => 0x294436,
            RowKind::Removed => 0x484a4a,
            _ => 0x385570,
        }
    }
    pub fn line_color(&self) -> u32 {
        if self.kind() == RowKind::Changed {
            CHANGED_LINE_COLOR
        } else {
            self.color()
        }
    }
}

/// Matches PrevNextDifferenceIterableBase, including empty changes and caret bounds.
pub fn navigation_target(
    blocks: &[Block],
    side: usize,
    row: usize,
    line_count: usize,
    forward: bool,
) -> Option<usize> {
    let first = blocks.first()?;
    if side > 1 {
        return None;
    }
    if forward {
        if row >= line_count.saturating_sub(1) {
            return None;
        }
        let index = blocks.partition_point(|block| block.start[side] <= row);
        (index < blocks.len()).then_some(index)
    } else {
        if first.end[side] > row || first.start[side] >= row {
            return None;
        }
        blocks
            .partition_point(|block| block.end[side] <= row && block.start[side] < row)
            .checked_sub(1)
    }
}

/// Logical line boundaries for the default, unaligned two-pane comparison.
#[derive(Debug, Default)]
pub struct Map {
    anchors: Vec<[usize; 2]>,
}

/// Editor panes already own their text. Retain change boundaries, not patch rows.
#[derive(Debug, Default)]
pub struct Comparison {
    pub map: Map,
    pub truncated: bool,
    pub binary: bool,
}

impl Comparison {
    pub fn parse(patch: &str, truncated: bool, line_counts: [usize; 2]) -> Self {
        let binary = patch
            .lines()
            .any(|line| line.starts_with("Binary files") || line.starts_with("GIT binary patch"));
        if truncated || binary {
            return Self {
                truncated,
                binary,
                ..Self::default()
            };
        }
        let invalid = || Self {
            truncated: true,
            ..Self::default()
        };
        let mut anchors = vec![[0, 0]];
        let mut cursor = [0usize; 2];
        let mut remaining = None::<[usize; 2]>;
        let mut start = None;
        for line in patch.lines() {
            if let Some(header) = line.strip_prefix("@@ ") {
                if remaining.is_some_and(|counts| counts != [0, 0]) {
                    return invalid();
                }
                if let Some(start) = start.take() {
                    anchors.extend([start, cursor]);
                }
                let mut parts = header.split_whitespace();
                let range = |text: Option<&str>, prefix| -> Option<(usize, usize)> {
                    let mut parts = text?.strip_prefix(prefix)?.split(',');
                    let number = parts.next()?.parse::<usize>().ok()?;
                    let count = parts.next().map_or(Some(1), |part| part.parse().ok())?;
                    if parts.next().is_some() || (count > 0 && number == 0) {
                        return None;
                    }
                    Some((if count == 0 { number } else { number - 1 }, count))
                };
                let (Some(before), Some(after)) =
                    (range(parts.next(), '-'), range(parts.next(), '+'))
                else {
                    return invalid();
                };
                if parts.next() != Some("@@") {
                    return invalid();
                }
                let bases = [before.0, after.0];
                let counts = [before.1, after.1];
                for side in 0..2 {
                    if bases[side] < cursor[side]
                        || bases[side]
                            .checked_add(counts[side])
                            .is_none_or(|end| end > line_counts[side])
                    {
                        return invalid();
                    }
                }
                if bases[0] - cursor[0] != bases[1] - cursor[1] {
                    return invalid();
                }
                cursor = bases;
                remaining = Some(counts);
            } else if let Some(counts) = &mut remaining {
                if line.starts_with("\\ No newline") {
                    continue;
                }
                let consume = match line.as_bytes().first() {
                    Some(b' ') => {
                        if let Some(start) = start.take() {
                            anchors.extend([start, cursor]);
                        }
                        [1, 1]
                    }
                    Some(b'-') => {
                        start.get_or_insert(cursor);
                        [1, 0]
                    }
                    Some(b'+') => {
                        start.get_or_insert(cursor);
                        [0, 1]
                    }
                    _ => return invalid(),
                };
                for side in 0..2 {
                    if counts[side] < consume[side] {
                        return invalid();
                    }
                    counts[side] -= consume[side];
                    cursor[side] += consume[side];
                }
            }
        }
        if remaining.is_some_and(|counts| counts != [0, 0]) {
            return invalid();
        }
        if let Some(start) = start {
            anchors.extend([start, cursor]);
        }
        if anchors.len() == 1 {
            return Self::default();
        }
        Self {
            map: Map::finish(anchors, cursor, line_counts),
            ..Self::default()
        }
    }
}

impl Map {
    pub fn new(document: &Document, line_counts: [usize; 2]) -> Self {
        if document.truncated || document.binary || document.changes.is_empty() {
            return Self::default();
        }
        let mut anchors = vec![[0, 0]];
        let mut cursor = [0, 0];
        let mut start = None;
        for row in document.rows() {
            if row.kind == RowKind::Context {
                if let Some(start) = start.take() {
                    anchors.extend([start, cursor]);
                }
            } else if start.is_none() {
                start = Some(cursor);
            }
            if let Some(line) = &row.before {
                cursor[0] = line.number();
            }
            if let Some(line) = &row.after {
                cursor[1] = line.number();
            }
        }
        if let Some(start) = start {
            anchors.extend([start, cursor]);
        }
        Self::finish(anchors, cursor, line_counts)
    }

    fn finish(mut anchors: Vec<[usize; 2]>, cursor: [usize; 2], line_counts: [usize; 2]) -> Self {
        // Git omits the final empty logical line from its patch rows.
        // Unequal final-line states belong to the last changed block.
        let tail = [
            line_counts[0].saturating_sub(cursor[0]),
            line_counts[1].saturating_sub(cursor[1]),
        ];
        if tail[0] != tail[1]
            && let Some(end) = anchors.last_mut()
            && *end == cursor
        {
            *end = line_counts;
        }
        anchors.push(line_counts);
        Self { anchors }
    }

    /// Matches BaseSyncScrollable.transferLine, including duplicate boundaries.
    pub fn transfer(&self, side: usize, line: usize) -> usize {
        let peer = 1 - side;
        let end = self.anchors.partition_point(|anchor| anchor[side] < line);
        let start = end.saturating_sub(1);
        let Some(last) = self.anchors.get(end).or_else(|| self.anchors.last()) else {
            return line;
        };
        let first = self.anchors.get(start).unwrap_or(last);
        if first[side] == line {
            first[peer]
        } else if last[side] == line {
            last[peer]
        } else if last[side] < line {
            last[peer].saturating_add(line - last[side])
        } else {
            first[peer]
                .saturating_add(line - first[side])
                .min(last[peer])
        }
    }

    pub fn change_starts(&self) -> impl Iterator<Item = [usize; 2]> + '_ {
        self.blocks().map(|block| block.start)
    }

    pub fn blocks(&self) -> impl Iterator<Item = Block> + '_ {
        self.anchors
            .get(1..self.anchors.len().saturating_sub(1))
            .unwrap_or_default()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bounds| Block {
                start: bounds[0],
                end: bounds[1],
            })
    }

    /// Keep the line at one third of the viewport in phase with the peer.
    pub fn vertical_offset(
        &self,
        side: usize,
        offset: f32,
        height: f32,
        line_height: f32,
        peer_offset: f32,
    ) -> Option<f32> {
        if line_height <= 0.
            || ![offset, height, line_height, peer_offset]
                .iter()
                .all(|v| v.is_finite())
        {
            return None;
        }
        let middle = (height / 3.).floor();
        let position = offset.max(0.) + middle;
        let line = (position / line_height).floor() as usize;
        let converted = self.transfer(side, line);
        let correction = position % line_height;
        let target = converted as f32 * line_height - middle + correction;
        let minor_backward =
            correction < line_height / 2. && line > 0 && converted == self.transfer(side, line - 1);
        let minor_forward = correction > line_height / 2.
            && converted == self.transfer(side, line.saturating_add(1));
        if ((minor_backward && target < peer_offset) || (minor_forward && target > peer_offset))
            && (target - peer_offset).abs() < line_height
        {
            None
        } else {
            Some(target.max(0.))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_uses_the_active_caret_and_reference_empty_change_boundaries() {
        let blocks = [
            Block {
                start: [40, 40],
                end: [40, 100],
            },
            Block {
                start: [120, 180],
                end: [140, 180],
            },
            Block {
                start: [200, 240],
                end: [200, 241],
            },
        ];
        for (side, row, forward, expected) in [
            (1, 0, true, Some(0)),
            (1, 40, true, Some(1)),
            (1, 70, true, Some(1)),
            (1, 70, false, None),
            (1, 100, false, Some(0)),
            (1, 180, false, Some(0)),
            (1, 181, false, Some(1)),
            (1, 240, false, Some(1)),
            (1, 241, false, Some(2)),
            (1, 241, true, None),
            (0, 0, false, None),
            (0, 40, true, Some(1)),
            (0, 40, false, None),
            (0, 41, false, Some(0)),
            (0, 120, false, Some(0)),
            (0, 130, false, Some(0)),
            (0, 140, false, Some(1)),
            (0, 200, true, None),
        ] {
            assert_eq!(
                navigation_target(&blocks, side, row, [201, 242][side], forward),
                expected,
                "side={side} row={row} forward={forward}"
            );
        }
        assert_eq!(navigation_target(&[], 0, 0, 1, true), None);
    }

    #[test]
    fn compact_comparison_storage_depends_on_change_count_not_line_count() {
        let mut patch = String::from("@@ -1,500000 +1 @@\n");
        for _ in 0..500_000 {
            patch.push_str("-x\n");
        }
        patch.push_str("+replacement\n");
        let comparison = Comparison::parse(&patch, false, [500_001, 2]);
        assert!(!comparison.truncated && !comparison.binary);
        assert_eq!(
            comparison.map.anchors,
            [[0, 0], [0, 0], [500_000, 1], [500_001, 2]]
        );
        assert!(comparison.map.anchors.capacity() * std::mem::size_of::<[usize; 2]>() <= 128);
    }

    #[test]
    fn incomplete_or_invalid_editor_patch_never_enables_transfer() {
        for patch in [
            "@@ -1,2 +1 @@\n-old\n+new\n",
            "@@ -1 +1 @@\n-old\n+new\n+extra\n",
            "@@ -0 +1 @@\n-old\n+new\n",
            "@@ -1 +2 @@\n-old\n+new\n",
            "@@ -18446744073709551615,2 +1 @@\n-old\n+new\n",
            "@@ -1,2,3 +1 @@\n-old\n+new\n",
            "@@ -1 +1 BAD\n-old\n+new\n",
        ] {
            let comparison = Comparison::parse(patch, false, [10, 10]);
            assert!(
                comparison.truncated && comparison.map.anchors.is_empty(),
                "{patch:?}"
            );
        }
        let truncated = Comparison::parse("@@ -1 +1 @@\n-a\n+b\n", true, [1, 1]);
        assert!(truncated.truncated && truncated.map.anchors.is_empty());
        let binary = Comparison::parse("Binary files before and after differ\n", false, [1, 1]);
        assert!(binary.binary && binary.map.anchors.is_empty());
    }

    #[test]
    fn change_selection_intersects_ranges_and_empty_boundary() {
        let block = Block {
            start: [2, 3],
            end: [4, 3],
        };
        assert!(block.selected(0, &(3..4)));
        assert!(!block.selected(0, &(4..5)));
        assert!(block.selected(1, &(3..4)));
        assert!(!block.selected(1, &(2..3)));
    }

    fn fixture() -> Map {
        // The reference fixture inserts 60 lines after line 40, then removes 20.
        let mut patch = String::from("@@ -1,200 +1,240 @@\n");
        for line in 1..=200 {
            patch.push_str(if (121..=140).contains(&line) {
                "-line\n"
            } else {
                " line\n"
            });
            if line == 40 {
                for _ in 0..60 {
                    patch.push_str("+inserted\n");
                }
            }
        }
        Map::new(&Document::parse(patch, false), [201, 241])
    }

    #[test]
    fn anchors_use_change_boundaries_without_allocating_per_line() {
        let map = fixture();
        assert_eq!(
            map.anchors,
            [
                [0, 0],
                [40, 40],
                [40, 100],
                [120, 180],
                [140, 180],
                [201, 241]
            ]
        );
        assert_eq!(map.anchors.len(), 2 * 2 + 2);
        assert_eq!(
            map.change_starts().collect::<Vec<_>>(),
            [[40, 40], [120, 180]]
        );
        for (side, line, expected) in [
            (0, 39, 39),
            (0, 40, 40),
            (0, 41, 101),
            (0, 130, 180),
            (0, 140, 180),
            (1, 70, 40),
            (1, 180, 120),
            (1, 181, 141),
            (1, 241, 201),
            (1, 300, 260),
        ] {
            assert_eq!(
                map.transfer(side, line),
                expected,
                "side={side}, line={line}"
            );
        }
    }

    #[test]
    fn reference_native_offsets_match_in_both_directions() {
        let map = fixture();
        assert_eq!(map.vertical_offset(1, 3520., 1214., 22., 836.), Some(2200.));
        assert_eq!(
            map.vertical_offset(0, 1320., 1214., 22., 3520.),
            Some(2640.)
        );
        // Fractional wheel movement retains the line phase.
        assert_eq!(map.vertical_offset(1, 3520.5, 200., 22., 0.), Some(2200.5));
    }

    #[test]
    fn changed_block_does_not_jitter_by_less_than_a_line() {
        let map = fixture();
        assert_eq!(map.vertical_offset(1, 50. * 22. + 4., 0., 22., 890.), None);
        assert_eq!(map.vertical_offset(1, 50. * 22. + 18., 0., 22., 890.), None);
        assert_eq!(
            map.vertical_offset(1, 50. * 22. + 4., 0., 22., 950.),
            Some(884.)
        );
    }

    #[test]
    fn identity_and_empty_side_boundaries_are_safe() {
        let map = Map::default();
        assert_eq!(map.transfer(0, 0), 0);
        assert_eq!(map.transfer(1, 5000), 5000);
        assert_eq!(map.vertical_offset(0, 12.5, 400., 22., 0.), Some(12.5));
        let map = Map::new(
            &Document::parse("@@ -0,0 +1,2 @@\n+one\n+two\n".into(), false),
            [1, 3],
        );
        assert_eq!(map.transfer(1, 1), 0);
        assert_eq!(map.transfer(1, 2), 0);
        assert_eq!(map.transfer(1, 3), 1);
        let mut document = Document::parse("@@ -1 +1 @@\n-a\n+b\n".into(), true);
        assert!(Map::new(&document, [1, 1]).anchors.is_empty());
        document.truncated = false;
        document.binary = true;
        assert!(Map::new(&document, [1, 1]).anchors.is_empty());
    }
}
