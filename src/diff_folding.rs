use crate::diff_scroll::Block;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub lines: Range<u32>,
    pub group: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Level([Range<u32>; 2]);

struct Group {
    levels: Vec<Level>,
    expanded: usize,
}

#[derive(Default)]
pub struct Model {
    groups: Vec<Group>,
}

impl Model {
    /// FoldingModelSupport uses nested contexts of 4, 8, and 16 lines.
    pub fn update(&mut self, blocks: &[Block], counts: [usize; 2], collapsed: bool) {
        let mut groups = Vec::new();
        for gap in 0..=blocks.len() {
            let starts = gap.checked_sub(1).map(|i| blocks[i].end);
            let ends = blocks.get(gap).map(|block| block.start);
            let mut levels = Vec::new();
            for context in [4, 8, 16] {
                let ranges = [0, 1].map(|side| {
                    let start = starts.map_or(0, |lines| lines[side].saturating_add(context));
                    let end =
                        ends.map_or(counts[side], |lines| lines[side].saturating_sub(context));
                    if end >= start.saturating_add(2) {
                        start as u32..end as u32
                    } else {
                        0..0
                    }
                });
                let level = Level(ranges);
                if level.0.iter().any(|range| !range.is_empty()) && levels.last() != Some(&level) {
                    levels.push(level);
                }
            }
            if levels.is_empty() {
                continue;
            }
            let key = &levels[0];
            let index = self.groups.partition_point(|group| {
                (group.levels[0].0[0].start, group.levels[0].0[1].start)
                    < (key.0[0].start, key.0[1].start)
            });
            let expanded = self
                .groups
                .get(index)
                .filter(|group| group.levels == levels)
                .map_or_else(
                    || if collapsed { 0 } else { levels.len() },
                    |group| group.expanded,
                );
            groups.push(Group { levels, expanded });
        }
        self.groups = groups;
    }

    pub fn collapse_all(&mut self) {
        for group in &mut self.groups {
            group.expanded = 0;
        }
    }
    pub fn expand_all(&mut self) {
        for group in &mut self.groups {
            group.expanded = group.levels.len();
        }
    }
    pub fn has_folds(&self) -> bool {
        self.groups
            .iter()
            .any(|group| group.expanded < group.levels.len())
    }

    pub fn expand(&mut self, group: usize) -> bool {
        if let Some(group) = self.groups.get_mut(group)
            && group.expanded < group.levels.len()
        {
            group.expanded += 1;
            true
        } else {
            false
        }
    }

    pub fn reveal(&mut self, side: usize, row: usize) -> bool {
        let mut changed = false;
        for group in &mut self.groups {
            while group
                .levels
                .get(group.expanded)
                .is_some_and(|level| level.0[side].contains(&(row as u32)))
            {
                group.expanded += 1;
                changed = true;
            }
        }
        changed
    }

    pub fn regions(&self, side: usize) -> impl Iterator<Item = Spec> + '_ {
        self.groups
            .iter()
            .enumerate()
            .filter_map(move |(index, group)| {
                let level = group.levels.get(group.expanded)?;
                (!level.0[side].is_empty()).then(|| Spec {
                    lines: level.0[side].clone(),
                    group: index as u32,
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn blocks() -> [Block; 2] {
        [
            Block {
                start: [40, 40],
                end: [40, 100],
            },
            Block {
                start: [120, 180],
                end: [140, 180],
            },
        ]
    }
    #[test]
    fn native_reference_ranges_and_nested_expansion_are_paired() {
        let mut model = Model::default();
        model.update(&blocks(), [201, 241], true);
        assert_eq!(
            model.regions(0).map(|s| s.lines).collect::<Vec<_>>(),
            [0..36, 44..116, 144..201]
        );
        assert_eq!(
            model.regions(1).map(|s| s.lines).collect::<Vec<_>>(),
            [0..36, 104..176, 184..241]
        );
        assert!(model.expand(1));
        assert_eq!(model.regions(0).nth(1).unwrap().lines, 48..112);
        assert_eq!(model.regions(1).nth(1).unwrap().lines, 108..172);
        assert!(model.expand(1));
        assert_eq!(model.regions(0).nth(1).unwrap().lines, 56..104);
        assert!(model.expand(1));
        assert!(!model.expand(1));
        assert_eq!(model.regions(0).count(), 2);
    }

    #[test]
    fn caret_protection_and_rediff_preserve_only_matching_ranges() {
        let mut model = Model::default();
        model.update(&blocks(), [201, 241], true);
        assert!(model.reveal(1, 105));
        assert_eq!(model.regions(0).nth(1).unwrap().lines, 48..112);
        assert!(!model.reveal(1, 105));
        model.update(&blocks(), [201, 241], true);
        assert_eq!(model.regions(1).nth(1).unwrap().lines, 108..172);
        assert!(model.reveal(0, 80));
        assert_eq!(model.regions(1).count(), 2);
        model.collapse_all();
        assert_eq!(model.regions(1).count(), 3);
        model.update(&blocks(), [201, 241], false);
        // A changed default does not overwrite the cached state of matching ranges.
        assert_eq!(model.regions(0).count(), 3);
        model.expand_all();
        assert_eq!(model.regions(0).count(), 0);
    }

    #[test]
    fn changed_defaults_apply_to_new_ranges_and_preserve_existing_expansion() {
        let mut model = Model::default();
        model.update(&blocks(), [201, 241], false);
        assert!(!model.has_folds());
        model.update(&blocks(), [201, 241], true);
        assert!(!model.has_folds());
        model.update(&blocks(), [202, 242], true);
        assert_eq!(
            model
                .regions(0)
                .map(|region| (region.lines.start, region.lines.end))
                .collect::<Vec<_>>(),
            [(144, 202)]
        );
        model.update(&blocks(), [202, 242], false);
        assert!(model.has_folds());
        model.expand_all();
        assert!(!model.has_folds());
    }

    #[test]
    fn tiny_gaps_stay_visible_and_large_ranges_use_constant_storage() {
        let mut model = Model::default();
        model.update(&[], [1, 1], true);
        assert_eq!(model.regions(0).count(), 0);
        model.update(&[], [1_000_000, 1_000_000], true);
        assert_eq!(model.groups.len(), 1);
        assert_eq!(model.groups[0].levels.len(), 1);
        assert_eq!(model.regions(0).next().unwrap().lines, 0..1_000_000);
    }
}
