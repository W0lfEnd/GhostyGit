use crate::diff_scroll::Block;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Padding {
    pub line: u32,
    pub start: u32,
    pub rows: u32,
    pub block: u32,
    pub body: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Text(usize),
    Padding {
        line: usize,
        block: usize,
    },
    Fold {
        line: usize,
        end: usize,
        group: usize,
    },
}

#[derive(Clone, Debug)]
pub struct Fold {
    pub lines: std::ops::Range<u32>,
    pub visual: u32,
    pub group: u32,
    base: u32,
}

pub struct Projection {
    padding: Vec<Padding>,
    logical_rows: u32,
    visual_rows: u32,
    folds: Vec<Fold>,
}

impl Projection {
    pub fn identity(rows: usize) -> Self {
        Self {
            padding: Vec::new(),
            logical_rows: rows as u32,
            visual_rows: rows as u32,
            folds: Vec::new(),
        }
    }
    pub fn aligned(blocks: &[Block], counts: [usize; 2]) -> [Self; 2] {
        let mut views = counts.map(Self::identity);
        let mut logical = [0usize; 2];
        let mut visual = [0usize; 2];
        for (index, block) in blocks.iter().enumerate() {
            for side in 0..2 {
                visual[side] += block.start[side] - logical[side];
            }
            let top = visual[0].max(visual[1]);
            for side in 0..2 {
                views[side].add(
                    block.start[side],
                    visual[side],
                    top - visual[side],
                    index,
                    false,
                );
                visual[side] = top + block.end[side] - block.start[side];
            }
            let bottom = visual[0].max(visual[1]);
            for side in 0..2 {
                views[side].add(
                    block.end[side],
                    visual[side],
                    bottom - visual[side],
                    index,
                    true,
                );
                visual[side] = bottom;
            }
            logical = block.end;
        }
        for side in 0..2 {
            views[side].visual_rows = (visual[side] + counts[side] - logical[side]) as u32;
        }
        views
    }
    fn add(&mut self, line: usize, start: usize, rows: usize, block: usize, body: bool) {
        if rows > 0 {
            self.padding.push(Padding {
                line: line as u32,
                start: start as u32,
                rows: rows as u32,
                block: block as u32,
                body,
            });
        }
    }
    pub fn logical_rows(&self) -> usize {
        self.logical_rows as usize
    }
    pub fn visual_rows(&self) -> usize {
        self.visual_rows as usize
    }
    pub fn padding_count(&self) -> usize {
        self.padding.len()
    }
    pub fn fold_count(&self) -> usize {
        self.folds.len()
    }
    pub fn with_folds(
        mut self,
        specs: impl IntoIterator<Item = crate::diff_folding::Spec>,
    ) -> Self {
        let mut removed = 0;
        for spec in specs {
            let base = self.base_logical_to_visual(spec.lines.start as usize) as u32;
            self.folds.push(Fold {
                visual: base - removed,
                base,
                group: spec.group,
                lines: spec.lines.clone(),
            });
            removed += spec.lines.end - spec.lines.start - 1;
        }
        self.visual_rows -= removed;
        self
    }
    pub fn logical_to_visual(&self, line: usize) -> usize {
        let index = self
            .folds
            .partition_point(|fold| fold.lines.start as usize <= line);
        if index > 0 {
            let fold = &self.folds[index - 1];
            if line < fold.lines.end as usize {
                return fold.visual as usize;
            }
        }
        self.base_to_visual(self.base_logical_to_visual(line))
    }
    fn base_logical_to_visual(&self, line: usize) -> usize {
        let count = self
            .padding
            .partition_point(|padding| padding.line as usize <= line);
        if count == 0 {
            line
        } else {
            let padding = &self.padding[count - 1];
            line + padding.start as usize + padding.rows as usize - padding.line as usize
        }
    }
    pub fn row(&self, visual: usize) -> Row {
        if let Some(fold) = self.fold_at(visual) {
            return Row::Fold {
                line: fold.lines.start as usize,
                end: fold.lines.end as usize,
                group: fold.group as usize,
            };
        }
        self.base_row(self.visual_to_base(visual))
    }
    pub fn fold_at(&self, visual: usize) -> Option<&Fold> {
        let index = self
            .folds
            .partition_point(|fold| (fold.visual as usize) < visual);
        self.folds
            .get(index)
            .filter(|fold| fold.visual as usize == visual)
    }
    fn base_to_visual(&self, base: usize) -> usize {
        let index = self
            .folds
            .partition_point(|fold| fold.base as usize <= base);
        if index == 0 {
            base
        } else {
            let fold = &self.folds[index - 1];
            (base.saturating_sub(fold.base as usize + (fold.lines.end - fold.lines.start) as usize))
                + fold.visual as usize
                + usize::from(
                    base >= fold.base as usize + (fold.lines.end - fold.lines.start) as usize,
                )
        }
    }
    fn visual_to_base(&self, visual: usize) -> usize {
        let index = self
            .folds
            .partition_point(|fold| (fold.visual as usize) < visual);
        if index == 0 {
            visual
        } else {
            let fold = &self.folds[index - 1];
            visual - fold.visual as usize
                + fold.base as usize
                + (fold.lines.end - fold.lines.start) as usize
                - 1
        }
    }
    fn base_row(&self, visual: usize) -> Row {
        let count = self
            .padding
            .partition_point(|padding| padding.start as usize + padding.rows as usize <= visual);
        if let Some(padding) = self.padding.get(count)
            && padding.start as usize <= visual
        {
            return Row::Padding {
                line: padding.line as usize,
                block: padding.block as usize,
            };
        }
        let line = if count == 0 {
            visual
        } else {
            let padding = &self.padding[count - 1];
            visual + padding.line as usize - padding.start as usize - padding.rows as usize
        };
        Row::Text(line)
    }
    pub fn block_bounds(&self, block: &Block, index: usize, side: usize) -> std::ops::Range<usize> {
        let mut start = self.logical_to_visual(block.start[side]);
        if block.start[side] == block.end[side] {
            let first = self
                .padding
                .partition_point(|padding| (padding.line as usize) < block.start[side]);
            if let Some(padding) = self.padding[first..]
                .iter()
                .take_while(|padding| padding.line as usize == block.start[side])
                .find(|padding| padding.block as usize == index && padding.body)
            {
                start = self.base_to_visual(padding.start as usize);
            }
        }
        start..self.logical_to_visual(block.end[side])
    }
    pub fn visible_padding(&self, rows: std::ops::Range<usize>) -> impl Iterator<Item = Padding> {
        let begin = self.visual_to_base(rows.start);
        let end = self.visual_to_base(rows.end);
        let first = self
            .padding
            .partition_point(|padding| padding.start as usize + padding.rows as usize <= begin);
        self.padding[first..]
            .iter()
            .take_while(move |padding| (padding.start as usize) < end)
            .map(|padding| Padding {
                start: self.base_to_visual(padding.start as usize) as u32,
                ..*padding
            })
    }
    pub fn visible_folds(&self, rows: std::ops::Range<usize>) -> impl Iterator<Item = &Fold> {
        let first = self
            .folds
            .partition_point(|fold| (fold.visual as usize) < rows.start);
        self.folds[first..]
            .iter()
            .take_while(move |fold| (fold.visual as usize) < rows.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folded_rows_match_native_geometry_and_compose_with_alignment() {
        let blocks = fixture();
        let mut model = crate::diff_folding::Model::default();
        model.update(&blocks, [201, 241], true);
        let left = Projection::identity(201).with_folds(model.regions(0));
        let right = Projection::identity(241).with_folds(model.regions(1));
        assert_eq!([left.visual_rows(), right.visual_rows()], [39, 79]);
        assert_eq!(
            left.row(0),
            Row::Fold {
                line: 0,
                end: 36,
                group: 0
            }
        );
        assert_eq!(left.row(1), Row::Text(36));
        assert_eq!(left.logical_to_visual(35), 0);
        assert_eq!(left.logical_to_visual(40), 5);
        let [left, right] = Projection::aligned(&blocks, [201, 241]);
        let pair = [
            left.with_folds(model.regions(0)),
            right.with_folds(model.regions(1)),
        ];
        assert_eq!(pair.each_ref().map(|p| p.visual_rows()), [99, 99]);
        for (index, block) in blocks.iter().enumerate() {
            assert_eq!(
                pair[0].block_bounds(block, index, 0),
                pair[1].block_bounds(block, index, 1)
            );
        }
        let pad = pair[0].visible_padding(5..15).next().unwrap();
        assert_eq!((pad.start, pad.rows), (5, 60));
        assert_eq!(pair[0].visible_folds(0..99).count(), 3);
        for p in &pair {
            for visual in 0..p.visual_rows() {
                match p.row(visual) {
                    Row::Text(line) => assert_eq!(p.logical_to_visual(line), visual),
                    Row::Fold { line, end, .. } => {
                        assert_eq!(p.logical_to_visual(line), visual);
                        assert_eq!(p.logical_to_visual(end - 1), visual);
                    }
                    Row::Padding { .. } => {}
                }
            }
            assert_eq!(p.logical_to_visual(p.logical_rows()), p.visual_rows());
        }
    }
    fn fixture() -> Vec<Block> {
        vec![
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
    fn insertion_and_deletion_use_visual_padding_without_document_rows() {
        let blocks = fixture();
        let [left, right] = Projection::aligned(&blocks, [201, 241]);
        assert_eq!([left.logical_rows(), right.logical_rows()], [201, 241]);
        assert_eq!([left.visual_rows(), right.visual_rows()], [261, 261]);
        assert_eq!(left.padding.len(), 1);
        assert_eq!(right.padding.len(), 1);
        assert_eq!(left.row(40), Row::Padding { line: 40, block: 0 });
        assert_eq!(left.row(99), Row::Padding { line: 40, block: 0 });
        assert_eq!(left.row(100), Row::Text(40));
        assert_eq!(
            right.row(180),
            Row::Padding {
                line: 180,
                block: 1
            }
        );
        assert_eq!(right.row(200), Row::Text(180));
        for (index, block) in blocks.iter().enumerate() {
            assert_eq!(
                left.block_bounds(block, index, 0),
                right.block_bounds(block, index, 1)
            );
        }
        assert_eq!(left.block_bounds(&blocks[0], 0, 0), 40..100);
        assert_eq!(right.block_bounds(&blocks[1], 1, 1), 180..200);
    }
    #[test]
    fn every_real_line_round_trips_and_eof_includes_bottom_inlay() {
        let [left, right] = Projection::aligned(&fixture(), [201, 241]);
        for projection in [left, right] {
            for line in 0..=projection.logical_rows() + 2 {
                assert_eq!(
                    projection.row(projection.logical_to_visual(line)),
                    Row::Text(line)
                );
            }
        }
        let blocks = [Block {
            start: [0, 0],
            end: [1, 3],
        }];
        let [left, right] = Projection::aligned(&blocks, [1, 3]);
        assert_eq!(left.logical_to_visual(0), 0);
        assert_eq!(left.logical_to_visual(1), 3);
        assert_eq!(left.block_bounds(&blocks[0], 0, 0), 0..3);
        assert_eq!(right.block_bounds(&blocks[0], 0, 1), 0..3);
    }
    #[test]
    fn identity_and_large_padding_allocate_only_change_boundaries() {
        let normal = Projection::identity(100_001);
        assert!(normal.padding.is_empty());
        assert_eq!(normal.logical_to_visual(80_000), 80_000);
        let [left, right] = Projection::aligned(
            &[Block {
                start: [0, 0],
                end: [0, 100_000],
            }],
            [1, 100_001],
        );
        assert_eq!(left.padding.len(), 1);
        assert!(right.padding.is_empty());
        assert_eq!(left.visible_padding(55_000..55_012).count(), 1);
        assert_eq!(left.visual_rows(), 100_001);
        assert_eq!(std::mem::size_of::<Padding>(), 20);
    }

    #[test]
    fn prefix_and_body_padding_at_the_same_anchor_keep_distinct_boundaries() {
        let blocks = [Block {
            start: [2, 5],
            end: [2, 7],
        }];
        let [left, right] = Projection::aligned(&blocks, [4, 9]);
        assert_eq!(left.padding_count(), 2);
        assert_eq!(left.logical_to_visual(2), 7);
        assert_eq!(left.block_bounds(&blocks[0], 0, 0), 5..7);
        assert_eq!(right.block_bounds(&blocks[0], 0, 1), 5..7);
        assert_eq!(left.row(7), Row::Text(2));
        assert_eq!(left.visible_padding(4..6).count(), 2);
    }
}
