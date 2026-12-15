// Adapted from Rebased's GraphLayoutBuilder and Bek sorter (Apache-2.0).
// See THIRD_PARTY_NOTICES.md for the source paths and copyright notices.
use crate::{cancellation::Cancellation, git::GitError};
use std::{borrow::Cow, cmp::Reverse, collections::BinaryHeap};

type Result<T> = std::result::Result<T, GitError>;

/// A topological graph. Parent indexes preserve the order in each commit object.
/// Compact indexes keep messages, paths, and diffs outside the sorting workspace.
pub struct Graph<'a> {
    timestamps: Cow<'a, [i64]>,
    parents: Adjacency<'a>,
    children: Adjacency<'a>,
}

pub(crate) struct Slices<'a> {
    pub(crate) timestamps: &'a [i64],
    pub(crate) parent_offsets: &'a [u32],
    pub(crate) parents: &'a [u32],
    pub(crate) child_offsets: &'a [u32],
    pub(crate) children: &'a [u32],
}

struct Adjacency<'a> {
    offsets: Cow<'a, [u32]>,
    edges: Cow<'a, [u32]>,
}

impl Adjacency<'_> {
    fn at(&self, node: u32) -> &[u32] {
        &self.edges[self.offsets[node as usize] as usize..self.offsets[node as usize + 1] as usize]
    }

    fn reverse(&self, count: usize, cancellation: &mut Poll) -> Result<Adjacency<'static>> {
        let mut offsets = vec![0u32; count + 1];
        for &node in self.edges.iter() {
            cancellation.tick()?;
            offsets[node as usize + 1] += 1;
        }
        for node in 1..offsets.len() {
            offsets[node] = offsets[node]
                .checked_add(offsets[node - 1])
                .ok_or_else(index_limit)?;
        }
        let mut next = offsets.clone();
        let mut edges = vec![0; self.edges.len()];
        for node in 0..count as u32 {
            cancellation.tick()?;
            for &target in self.at(node) {
                edges[next[target as usize] as usize] = node;
                next[target as usize] += 1;
            }
        }
        Ok(Adjacency {
            offsets: offsets.into(),
            edges: edges.into(),
        })
    }
}

impl<'a> Graph<'a> {
    /// Missing parents (for example, at a shallow boundary) are absent from edges.
    /// Every loaded parent must follow its child. Duplicate parents are removed.
    pub fn new(timestamps: Vec<i64>, offsets: Vec<u32>, edges: Vec<u32>) -> Result<Self> {
        let count = timestamps.len();
        if count > u32::MAX as usize || edges.len() > u32::MAX as usize {
            return Err(index_limit());
        }
        if offsets.len() != count + 1
            || offsets.first() != Some(&0)
            || offsets.last().copied().map(|end| end as usize) != Some(edges.len())
            || offsets.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err(GitError("Invalid offsets in the history graph.".into()));
        }
        let mut parents = Adjacency {
            offsets: vec![0].into(),
            edges: Vec::with_capacity(edges.len()).into(),
        };
        let mut cancellation = Poll::new()?;
        for node in 0..count {
            let start = parents.edges.len();
            for &parent in &edges[offsets[node] as usize..offsets[node + 1] as usize] {
                cancellation.tick()?;
                if parent as usize <= node || parent as usize >= count {
                    return Err(GitError(
                        "The history graph is not in topological order.".into(),
                    ));
                }
                if !parents.edges[start..].contains(&parent) {
                    parents.edges.to_mut().push(parent);
                }
            }
            parents.offsets.to_mut().push(parents.edges.len() as u32);
        }
        drop(edges);
        drop(offsets);
        let children = parents.reverse(count, &mut cancellation)?;
        Ok(Self {
            timestamps: timestamps.into(),
            parents,
            children,
        })
    }

    pub fn node_count(&self) -> usize {
        self.timestamps.len()
    }

    pub(crate) fn slices(&self) -> Slices<'_> {
        Slices {
            timestamps: &self.timestamps,
            parent_offsets: &self.parents.offsets,
            parents: &self.parents.edges,
            child_offsets: &self.children.offsets,
            children: &self.children.edges,
        }
    }

    /// The caller supplies the unchanged arrays from an already validated graph.
    pub(crate) fn borrowed(data: Slices<'a>) -> Self {
        Self {
            timestamps: Cow::Borrowed(data.timestamps),
            parents: Adjacency {
                offsets: Cow::Borrowed(data.parent_offsets),
                edges: Cow::Borrowed(data.parents),
            },
            children: Adjacency {
                offsets: Cow::Borrowed(data.child_offsets),
                edges: Cow::Borrowed(data.children),
            },
        }
    }

    pub(crate) fn parents(&self, node: u32) -> &[u32] {
        self.parents.at(node)
    }

    pub(crate) fn children(&self, node: u32) -> &[u32] {
        self.children.at(node)
    }

    /// Include branch tips and graph heads in reference priority order.
    /// Sorting this complete graph precedes branch, text, and detail filtering.
    pub fn bek_order(&self, ordered_heads: &[u32]) -> Result<Vec<u32>> {
        let mut poll = Poll::new()?;
        let (layout, heads) = self.layout(ordered_heads, &mut poll)?;
        let (mut branches, mut restrictions) = self.branches(&layout, &heads, &mut poll)?;
        // The reference scans every branch on each step. A heap preserves its
        // timestamp and branch-index tie order without repeated full scans.
        let mut ready = BinaryHeap::new();
        let mut waiting = vec![u32::MAX; self.node_count()];
        for index in 0..branches.len() {
            self.prepare(
                index,
                &mut branches,
                &restrictions,
                &mut waiting,
                &mut ready,
                &mut poll,
            )?;
        }
        let mut inverse = Vec::with_capacity(self.node_count());
        while let Some(Reverse((_, index))) = ready.pop() {
            poll.tick()?;
            let end = branches[index].remaining;
            let start = branches[index].prepared.take().expect("prepared branch");
            // First release the complete block, as in BekBranchMerger.step().
            let mut unblocked = Vec::new();
            for &node in &branches[index].nodes[start..end] {
                for &up in restrictions.by_down.at(node) {
                    poll.tick()?;
                    restrictions.counts[up as usize] -= 1;
                    if restrictions.counts[up as usize] == 0 && waiting[up as usize] != u32::MAX {
                        unblocked.push(waiting[up as usize] as usize);
                        waiting[up as usize] = u32::MAX;
                    }
                }
            }
            inverse.extend(branches[index].nodes[start..end].iter().rev().copied());
            branches[index].remaining = start;
            for unblocked in unblocked {
                self.prepare(
                    unblocked,
                    &mut branches,
                    &restrictions,
                    &mut waiting,
                    &mut ready,
                    &mut poll,
                )?;
            }
            self.prepare(
                index,
                &mut branches,
                &restrictions,
                &mut waiting,
                &mut ready,
                &mut poll,
            )?;
        }
        if inverse.len() != self.node_count() {
            return Err(GitError(
                "IntelliSort did not order the complete history graph.".into(),
            ));
        }
        inverse.reverse();
        Ok(inverse)
    }

    fn layout(&self, ordered_heads: &[u32], poll: &mut Poll) -> Result<(Vec<u32>, Vec<u32>)> {
        let mut layout = vec![0; self.node_count()];
        let mut important = Vec::new();
        let mut stack = Vec::new();
        let mut next_layout = 1;
        for &head in ordered_heads {
            if head as usize >= self.node_count() {
                return Err(GitError("Invalid head in the history graph.".into()));
            }
            if layout[head as usize] != 0 {
                continue;
            }
            important.push(head);
            stack.push(head);
            while let Some(&node) = stack.last() {
                poll.tick()?;
                let first = layout[node as usize] == 0;
                if first {
                    layout[node as usize] = next_layout;
                }
                let next = self
                    .parents
                    .at(node)
                    .iter()
                    .find(|&&down| layout[down as usize] == 0);
                if let Some(&next) = next {
                    stack.push(next);
                } else {
                    if first {
                        next_layout += 1;
                    }
                    stack.pop();
                }
            }
        }
        if layout.contains(&0) {
            return Err(GitError("The history graph has an unlisted head.".into()));
        }
        Ok((layout, important))
    }

    fn branches(
        &self,
        layout: &[u32],
        heads: &[u32],
        poll: &mut Poll,
    ) -> Result<(Vec<Branch>, Restrictions)> {
        let mut done = vec![false; self.node_count()];
        let mut branches = Vec::new();
        let mut pairs = Vec::new();
        let mut stack = Vec::new();
        for &head in heads {
            if done[head as usize] {
                continue;
            }
            done[head as usize] = true;
            let mut nodes = vec![head];
            let start_layout = layout[head as usize];
            stack.push(head);
            while let Some(&node) = stack.last() {
                poll.tick()?;
                let mut next = None;
                for &down in self.parents.at(node).iter().rev() {
                    if done[down as usize] {
                        if layout[down as usize] < start_layout {
                            pairs.push((down, node));
                        }
                    } else if layout[node as usize] <= layout[down as usize]
                        && !self.children.at(down).iter().any(|&up| {
                            !done[up as usize] && layout[up as usize] <= layout[down as usize]
                        })
                    {
                        done[down as usize] = true;
                        nodes.push(down);
                        next = Some(down);
                        break;
                    }
                }
                if let Some(next) = next {
                    stack.push(next);
                } else {
                    stack.pop();
                }
            }
            branches.push(Branch {
                remaining: nodes.len(),
                nodes,
                prepared: None,
            });
        }
        if done.contains(&false) {
            return Err(GitError("IntelliSort did not visit every commit.".into()));
        }
        pairs.sort_unstable();
        pairs.dedup();
        let mut counts = vec![0; self.node_count()];
        let mut offsets = vec![0; self.node_count() + 1];
        let mut edges = Vec::with_capacity(pairs.len());
        for (down, up) in pairs {
            poll.tick()?;
            counts[up as usize] += 1;
            offsets[down as usize + 1] += 1;
            edges.push(up);
        }
        for node in 1..offsets.len() {
            offsets[node] += offsets[node - 1];
        }
        Ok((
            branches,
            Restrictions {
                counts,
                by_down: Adjacency {
                    offsets: offsets.into(),
                    edges: edges.into(),
                },
            },
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &self,
        index: usize,
        branches: &mut [Branch],
        restrictions: &Restrictions,
        waiting: &mut [u32],
        ready: &mut BinaryHeap<Reverse<(i64, usize)>>,
        poll: &mut Poll,
    ) -> Result<()> {
        let branch = &mut branches[index];
        if branch.remaining == 0 {
            return Ok(());
        }
        let tail = branch.nodes[branch.remaining - 1];
        if restrictions.counts[tail as usize] != 0 {
            waiting[tail as usize] = index as u32;
            return Ok(());
        }
        let mut start = branch.remaining - 1;
        while start > 0 {
            poll.tick()?;
            let up = branch.nodes[start - 1];
            let down = branch.nodes[start];
            if restrictions.counts[up as usize] != 0 {
                break;
            }
            let parents = self.parents.at(up);
            if !parents.contains(&down) {
                break;
            }
            if parents.len() == 1 {
                let delta = self.timestamps[up as usize].abs_diff(self.timestamps[down as usize]);
                if delta > 3 * 24 * 60 * 60 || branch.remaining - start > 20 && delta > 4 * 60 * 60
                {
                    break;
                }
            }
            start -= 1;
        }
        branch.prepared = Some(start);
        ready.push(Reverse((
            self.timestamps[branch.nodes[start] as usize],
            index,
        )));
        Ok(())
    }
}

struct Branch {
    nodes: Vec<u32>,
    remaining: usize,
    prepared: Option<usize>,
}
struct Restrictions {
    counts: Vec<u32>,
    by_down: Adjacency<'static>,
}

pub(crate) struct Poll {
    token: Option<Cancellation>,
    steps: usize,
}
impl Poll {
    pub(crate) fn new() -> Result<Self> {
        let result = Self {
            token: Cancellation::current(),
            steps: 0,
        };
        result.check()?;
        Ok(result)
    }
    pub(crate) fn tick(&mut self) -> Result<()> {
        self.steps += 1;
        if self.steps.is_multiple_of(1024) {
            self.check()?;
        }
        Ok(())
    }
    fn check(&self) -> Result<()> {
        if self.token.as_ref().is_some_and(Cancellation::is_cancelled) {
            Err(GitError("The Git read was cancelled.".into()))
        } else {
            Ok(())
        }
    }
}

fn index_limit() -> GitError {
    GitError("The history graph exceeds its index limit.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(parents: &[&[u32]], timestamps: Vec<i64>) -> Graph<'static> {
        let mut offsets = vec![0];
        let mut edges = Vec::new();
        for row in parents {
            edges.extend_from_slice(row);
            offsets.push(edges.len() as u32);
        }
        Graph::new(timestamps, offsets, edges).unwrap()
    }

    #[test]
    fn rebased_bek_fixtures() {
        // Exact expected node orders from linearBek/BekTest.kt in Rebased.
        for (parents, heads, expected) in [
            (
                vec![vec![1, 3], vec![4, 2], vec![4, 3], vec![], vec![]],
                vec![0],
                vec![0, 1, 2, 3, 4],
            ),
            (
                vec![vec![1, 2], vec![3], vec![4], vec![5], vec![5], vec![]],
                vec![0],
                vec![0, 2, 4, 1, 3, 5],
            ),
            (vec![vec![2], vec![2], vec![]], vec![0, 1], vec![1, 0, 2]),
            (
                vec![
                    vec![2, 3],
                    vec![4],
                    vec![4],
                    vec![5],
                    vec![6],
                    vec![6],
                    vec![],
                ],
                vec![0, 1],
                vec![1, 0, 3, 5, 2, 4, 6],
            ),
        ] {
            let rows: Vec<_> = parents.iter().map(Vec::as_slice).collect();
            let graph = graph(&rows, vec![0; parents.len()]);
            assert_eq!(graph.bek_order(&heads).unwrap(), expected);
        }
    }

    #[test]
    fn rejects_invalid_input_and_missing_heads() {
        assert!(Graph::new(vec![0], vec![0, 2], vec![0]).is_err());
        assert!(Graph::new(vec![0], vec![0, 1], vec![0]).is_err());
        let graph = graph(&[&[], &[]], vec![0, 0]);
        assert!(graph.bek_order(&[0]).is_err());
        assert!(graph.bek_order(&[2]).is_err());
        assert!(
            Graph::new(vec![], vec![0], vec![])
                .unwrap()
                .bek_order(&[])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn duplicate_parents_preserve_first_occurrence() {
        let repeated = graph(&[&[1, 2, 1, 2], &[3], &[3], &[]], vec![0; 4]);
        let unique = graph(&[&[1, 2], &[3], &[3], &[]], vec![0; 4]);
        assert_eq!(
            repeated.bek_order(&[0]).unwrap(),
            unique.bek_order(&[0]).unwrap()
        );
    }

    #[test]
    fn deep_history_does_not_use_the_call_stack() {
        let count = 100_000;
        let graph = Graph::new(
            vec![0; count],
            (0..count as u32).chain([count as u32 - 1]).collect(),
            (1..count as u32).collect(),
        )
        .unwrap();
        assert_eq!(
            graph.bek_order(&[0]).unwrap(),
            (0..count as u32).collect::<Vec<_>>()
        );
    }

    #[test]
    fn original_java_bek_oracle() {
        #[derive(serde::Deserialize)]
        struct Fixture {
            revision: String,
            cases: Vec<Case>,
        }
        #[derive(serde::Deserialize)]
        struct Case {
            parents: Vec<Vec<u32>>,
            timestamps: Vec<i64>,
            heads: Vec<u32>,
            expected: Vec<u32>,
        }
        let fixture: Fixture =
            serde_json::from_str(include_str!("../tests/data/bek-reference.json")).unwrap();
        assert_eq!(fixture.revision, "9f02ffbcfe22f35741991d51f9789eddd9a007ff");
        assert_eq!(fixture.cases.len(), 324);
        for (index, case) in fixture.cases.into_iter().enumerate() {
            let rows: Vec<_> = case.parents.iter().map(Vec::as_slice).collect();
            let graph = graph(&rows, case.timestamps);
            let actual = graph.bek_order(&case.heads).unwrap();
            assert_eq!(actual, case.expected, "reference case {index}");
            assert_eq!(
                Graph::borrowed(graph.slices())
                    .bek_order(&case.heads)
                    .unwrap(),
                case.expected,
                "borrowed reference case {index}"
            );
            let mut position = vec![0; actual.len()];
            for (index, &node) in actual.iter().enumerate() {
                position[node as usize] = index;
            }
            for (node, parents) in case.parents.iter().enumerate() {
                for &parent in parents {
                    assert!(position[node] < position[parent as usize]);
                }
            }
        }
    }

    #[test]
    fn cancelled_sort_does_not_start() {
        let graph = graph(&[&[1], &[]], vec![0; 2]);
        let cancellation = Cancellation::new();
        cancellation.cancel();
        assert!(
            cancellation
                .run(|| graph.bek_order(&[0]))
                .unwrap_err()
                .0
                .contains("cancelled")
        );
    }

    #[test]
    fn many_branches_preserve_reference_ties() {
        let count = 20_000;
        let graph = Graph::new(
            vec![0; count],
            (0..count as u32).chain([count as u32 - 1]).collect(),
            vec![count as u32 - 1; count - 1],
        )
        .unwrap();
        let order = graph
            .bek_order(&(0..count as u32 - 1).collect::<Vec<_>>())
            .unwrap();
        let expected: Vec<_> = (0..count as u32 - 1)
            .rev()
            .chain([count as u32 - 1])
            .collect();
        assert_eq!(order, expected);
    }
}
