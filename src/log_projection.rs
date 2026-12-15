// Adapted from Rebased DottedFilterEdgesGenerator and FirstParentController.
// See THIRD_PARTY_NOTICES.md for the source paths and copyright notices.
use crate::{
    git::GitError,
    log_sort::{Graph, Poll},
};

pub(crate) struct Projection {
    pub(crate) visible: Vec<bool>,
    offsets: Vec<u32>,
    edges: Vec<(u32, bool)>,
}

impl Projection {
    pub(crate) fn parents(&self, node: u32) -> &[(u32, bool)] {
        &self.edges[self.offsets[node as usize] as usize..self.offsets[node as usize + 1] as usize]
    }

    /// The order contains every loaded node, before any detail filtering.
    /// Display edges never replace the parents in a commit object.
    pub(crate) fn build(
        graph: &Graph,
        order: &[u32],
        matching: &[bool],
        first_parent_heads: Option<&[u32]>,
    ) -> Result<Self, GitError> {
        let count = graph.node_count();
        if matching.len() != count || order.len() != count {
            return Err(invalid());
        }
        let mut poll = Poll::new()?;
        let mut rank = vec![u32::MAX; count];
        for (index, &node) in order.iter().enumerate() {
            poll.tick()?;
            let slot = rank.get_mut(node as usize).ok_or_else(invalid)?;
            if *slot != u32::MAX {
                return Err(invalid());
            }
            *slot = index as u32;
        }
        let parents = |node| {
            let parents = graph.parents(node);
            if first_parent_heads.is_some() {
                &parents[..parents.len().min(1)]
            } else {
                parents
            }
        };
        let children = |node| {
            graph.children(node).iter().copied().filter(move |&child| {
                first_parent_heads.is_none() || graph.parents(child).first() == Some(&node)
            })
        };
        let mut visible = matching.to_vec();
        if let Some(heads) = first_parent_heads {
            let mut visited = vec![false; count];
            for &head in heads {
                let mut node = head;
                loop {
                    poll.tick()?;
                    let visited = visited.get_mut(node as usize).ok_or_else(invalid)?;
                    if std::mem::replace(visited, true) {
                        break;
                    }
                    let Some(&parent) = parents(node).first() else {
                        break;
                    };
                    node = parent;
                }
            }
            for (visible, visited) in visible.iter_mut().zip(visited) {
                *visible &= visited;
            }
        }
        let mut dotted = Vec::new();
        // MAX represents the reference's MIN sentinel during the downward walk.
        let mut numbers = vec![u32::MAX; count];
        for &node in order {
            poll.tick()?;
            let mut nearest = u32::MAX;
            let mut adjacent = u32::MAX;
            for child in children(node) {
                poll.tick()?;
                let value = if !visible[node as usize] && visible[child as usize] {
                    rank[child as usize]
                } else {
                    numbers[child as usize]
                };
                let target = if visible[node as usize] && visible[child as usize] {
                    &mut adjacent
                } else {
                    &mut nearest
                };
                if value != u32::MAX && (*target == u32::MAX || value > *target) {
                    *target = value;
                }
            }
            numbers[node as usize] =
                if visible[node as usize] && (nearest == adjacent || nearest == u32::MAX) {
                    adjacent
                } else {
                    if visible[node as usize] {
                        dotted.push((order[nearest as usize], node));
                    }
                    nearest
                };
        }
        numbers.fill(u32::MAX);
        for &node in order.iter().rev() {
            poll.tick()?;
            let mut nearest = u32::MAX;
            let mut adjacent = u32::MAX;
            for &parent in parents(node) {
                poll.tick()?;
                if rank[parent as usize] <= rank[node as usize] {
                    return Err(invalid());
                }
                let value = if !visible[node as usize] && visible[parent as usize] {
                    rank[parent as usize]
                } else {
                    numbers[parent as usize]
                };
                if visible[node as usize] && visible[parent as usize] {
                    adjacent = adjacent.min(value);
                } else {
                    nearest = nearest.min(value);
                }
            }
            numbers[node as usize] =
                if visible[node as usize] && (nearest == adjacent || nearest == u32::MAX) {
                    adjacent
                } else {
                    if visible[node as usize] {
                        dotted.push((node, order[nearest as usize]));
                    }
                    nearest
                };
        }
        drop(numbers);
        drop(rank);
        dotted.sort_unstable();
        dotted.dedup();
        let mut offsets = Vec::with_capacity(count + 1);
        let mut edges = Vec::new();
        offsets.push(0);
        let mut extra = dotted.into_iter().peekable();
        for node in 0..count as u32 {
            poll.tick()?;
            if visible[node as usize] {
                for &parent in parents(node) {
                    if visible[parent as usize] {
                        edges.push((parent, false));
                    }
                }
                while extra.peek().is_some_and(|&(child, _)| child == node) {
                    let (_, parent) = extra.next().expect("dotted edge");
                    edges.push((parent, true));
                }
            }
            offsets.push(u32::try_from(edges.len()).map_err(|_| invalid())?);
        }
        Ok(Self {
            visible,
            offsets,
            edges,
        })
    }
}

fn invalid() -> GitError {
    GitError("Invalid metadata in the filtered history graph.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(parents: &[&[u32]]) -> Graph<'static> {
        let mut offsets = vec![0];
        let mut edges = Vec::new();
        for row in parents {
            edges.extend_from_slice(row);
            offsets.push(edges.len() as u32);
        }
        Graph::new(vec![0; parents.len()], offsets, edges).unwrap()
    }
    fn check(parents: &[&[u32]], hidden: &[u32], expected: &[(u32, u32, bool)]) {
        let graph = graph(parents);
        let order: Vec<_> = (0..graph.node_count() as u32).collect();
        let matching: Vec<_> = order.iter().map(|node| !hidden.contains(node)).collect();
        let projection = Projection::build(&graph, &order, &matching, None).unwrap();
        let mut actual: Vec<_> = order
            .iter()
            .flat_map(|&node| {
                projection
                    .parents(node)
                    .iter()
                    .map(move |&(parent, dotted)| (node, parent, dotted))
            })
            .collect();
        actual.sort_unstable();
        let mut expected = expected.to_vec();
        expected.sort_unstable();
        assert_eq!(actual, expected);
    }
    #[test]
    fn original_reference_dotted_filter_fixtures() {
        check(&[&[1], &[2], &[]], &[1], &[(0, 2, true)]);
        check(
            &[&[2], &[2], &[3], &[]],
            &[2],
            &[(0, 3, true), (1, 3, true)],
        );
        check(
            &[&[1], &[2, 3], &[], &[]],
            &[1],
            &[(0, 2, true), (0, 3, true)],
        );
        check(
            &[&[1, 2], &[3, 4], &[4, 5], &[], &[], &[]],
            &[1, 2],
            &[(0, 3, true), (0, 4, true), (0, 5, true)],
        );
        check(
            &[&[3], &[3, 4], &[4], &[5], &[5], &[]],
            &[3, 4],
            &[(0, 5, true), (1, 5, true), (2, 5, true)],
        );
        check(
            &[&[1, 2], &[3], &[4], &[5], &[5], &[]],
            &[3, 4],
            &[(0, 1, false), (0, 2, false), (1, 5, true), (2, 5, true)],
        );
        check(
            &[&[1, 2], &[3], &[4], &[5], &[5], &[]],
            &[1, 2],
            &[(0, 3, true), (0, 4, true), (3, 5, false), (4, 5, false)],
        );
        check(
            &[&[2], &[3], &[3], &[4], &[5], &[]],
            &[3, 4],
            &[(0, 2, false), (1, 5, true), (2, 5, true)],
        );
    }

    #[test]
    fn a_direct_edge_and_a_collapsed_path_keep_distinct_styles() {
        check(&[&[1, 2], &[2], &[]], &[1], &[(0, 2, false), (0, 2, true)]);
    }
    #[test]
    fn first_parent_filters_traversal_before_matching() {
        let graph = graph(&[&[1], &[2, 3], &[4], &[4], &[]]);
        let projection = Projection::build(
            &graph,
            &[0, 1, 2, 3, 4],
            &[false, true, false, true, true],
            Some(&[0]),
        )
        .unwrap();
        assert_eq!(projection.visible, [false, true, false, false, true]);
        assert_eq!(projection.parents(1), [(4, true)]);
        assert!(projection.parents(3).is_empty());
        let selected = Projection::build(&graph, &[0, 1, 2, 3, 4], &[true; 5], Some(&[3])).unwrap();
        assert_eq!(selected.visible, [false, false, false, true, true]);
        assert_eq!(selected.parents(3), [(4, false)]);
    }
    #[test]
    fn no_hidden_endpoint_or_unbounded_path_expansion_in_a_sparse_large_graph() {
        let count = 100_000;
        let graph = Graph::new(
            vec![0; count],
            (0..count as u32)
                .chain(std::iter::once(count as u32 - 1))
                .collect(),
            (1..count as u32).collect(),
        )
        .unwrap();
        let order: Vec<_> = (0..count as u32).collect();
        let matching: Vec<_> = order.iter().map(|node| node % 997 == 0).collect();
        let result = Projection::build(&graph, &order, &matching, None).unwrap();
        assert_eq!(
            result.edges.len(),
            matching.iter().filter(|&&yes| yes).count() - 1
        );
        for &(parent, dotted) in &result.edges {
            assert!(matching[parent as usize] && dotted);
        }
        assert_eq!(result.parents(0), [(997, true)]);
    }
    #[test]
    fn invalid_orders_and_cancelled_reads_fail() {
        let graph = graph(&[&[1], &[]]);
        assert!(Projection::build(&graph, &[1, 0], &[true; 2], None).is_err());
        assert!(Projection::build(&graph, &[0, 0], &[true; 2], None).is_err());
        let token = crate::cancellation::Cancellation::new();
        token.cancel();
        token.run(|| assert!(Projection::build(&graph, &[0, 1], &[true; 2], None).is_err()));
    }
}
