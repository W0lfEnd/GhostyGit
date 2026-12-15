use crate::git::Commit;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parent {
    pub id: String,
    pub dotted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub color: i32,
    pub dotted: bool,
}

#[derive(Clone, Debug)]
pub struct GraphRow {
    pub lane: usize,
    pub color: i32,
    pub head: bool,
    pub incoming: Vec<Edge>,
    pub arriving: Vec<Edge>,
    pub outgoing: Vec<Edge>,
}

#[derive(Clone)]
struct Lane {
    id: Arc<str>,
    color: i32,
    dotted: bool,
}

#[derive(Default)]
pub struct Graph {
    lanes: Vec<Lane>,
    next_color: i32,
}

impl Graph {
    pub fn append(&mut self, commits: &[Commit]) -> Vec<GraphRow> {
        self.append_projected(commits, None)
    }

    pub fn append_projected(
        &mut self,
        commits: &[Commit],
        projected: Option<&[Vec<Parent>]>,
    ) -> Vec<GraphRow> {
        assert!(projected.is_none_or(|parents| parents.len() == commits.len()));
        commits
            .iter()
            .enumerate()
            .map(|(index, commit)| {
                let parents: Vec<_> = projected.map_or_else(
                    || {
                        commit
                            .parents
                            .iter()
                            .map(|id| (id.as_str(), false))
                            .collect()
                    },
                    |projected| {
                        projected[index]
                            .iter()
                            .map(|parent| (parent.id.as_str(), parent.dotted))
                            .collect()
                    },
                );
                let existing_lane = self.lanes.iter().position(|lane| *lane.id == commit.id);
                let lane = existing_lane.unwrap_or_else(|| {
                    let lane = self.lanes.len();
                    let refs = crate::references::parse(&commit.decorations);
                    let name = refs
                        .iter()
                        .find(|r| {
                            matches!(
                                r.kind,
                                crate::references::Kind::Local
                                    | crate::references::Kind::Remote
                                    | crate::references::Kind::Other
                            )
                        })
                        .map(|r| r.name);
                    let color = name.map_or(self.next_color + 1, reference_color_id);
                    self.lanes.push(Lane {
                        id: Arc::from(commit.id.as_str()),
                        color,
                        dotted: false,
                    });
                    self.next_color += 1;
                    lane
                });
                let color = self.lanes[lane].color;
                let before = std::mem::take(&mut self.lanes);
                let arriving = before
                    .iter()
                    .enumerate()
                    .filter(|(_, target)| *target.id == commit.id)
                    .filter(|_| existing_lane.is_some())
                    .map(|(from, target)| Edge {
                        from,
                        to: lane,
                        color: target.color,
                        dotted: target.dotted,
                    })
                    .collect();
                self.lanes = before
                    .iter()
                    .filter(|target| *target.id != commit.id)
                    .cloned()
                    .collect();
                for (index, &(parent, dotted)) in parents.iter().enumerate() {
                    if !self
                        .lanes
                        .iter()
                        .any(|target| &*target.id == parent && target.dotted == dotted)
                    {
                        let parent_color = if index == 0 {
                            color
                        } else {
                            let c = self.next_color + 1;
                            self.next_color += 1;
                            c
                        };
                        self.lanes.insert(
                            (lane + index).min(self.lanes.len()),
                            Lane {
                                id: Arc::from(parent),
                                color: parent_color,
                                dotted,
                            },
                        );
                    }
                }
                let incoming = before
                    .iter()
                    .enumerate()
                    .filter(|(_, target)| *target.id != commit.id)
                    .filter_map(|(from, target)| {
                        self.lanes
                            .iter()
                            .position(|next| next.id == target.id && next.dotted == target.dotted)
                            .map(|to| Edge {
                                from,
                                to,
                                color: target.color,
                                dotted: target.dotted,
                            })
                    })
                    .collect();
                let outgoing = parents
                    .iter()
                    .filter_map(|&(id, dotted)| {
                        self.lanes
                            .iter()
                            .position(|next| &*next.id == id && next.dotted == dotted)
                            .map(|to| Edge {
                                from: lane,
                                to,
                                color: self.lanes[to].color,
                                dotted,
                            })
                    })
                    .collect();
                GraphRow {
                    lane,
                    color,
                    head: !commit.decorations.is_empty(),
                    incoming,
                    arriving,
                    outgoing,
                }
            })
            .collect()
    }
}

pub fn reference_color_id(name: &str) -> i32 {
    name.encode_utf16().fold(0_i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(unit as i32)
    })
}

// Ported from Rebased DefaultColorGenerator with the Islands Dark theme values.
pub fn reference_color(id: i32) -> u32 {
    let component = |factor: i32, offset: i32| {
        ((id.wrapping_mul(factor).wrapping_add(offset) % 100).abs() + 70) as f32
    };
    let (r, g, b) = (component(200, 30), component(130, 50), component(90, 100));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let mut h = if delta == 0. {
        0.
    } else if max == r {
        (g - b) / delta
    } else if max == g {
        2. + (b - r) / delta
    } else {
        4. + (r - g) / delta
    };
    if h < 0. {
        h += 6.;
    }
    let f = h - h.floor();
    let (v, p, q, t) = (
        0.6,
        0.6 * 0.4,
        0.6 * (1. - 0.6 * f),
        0.6 * (1. - 0.6 * (1. - f)),
    );
    let (r, g, b) = match h as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    ((r * 255. + 0.5) as u32) << 16 | ((g * 255. + 0.5) as u32) << 8 | (b * 255. + 0.5) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    fn commit(id: &str, parents: &[&str]) -> Commit {
        Commit {
            id: id.into(),
            parents: parents.iter().map(|s| (*s).into()).collect(),
            ..Default::default()
        }
    }
    #[test]
    fn merge_lanes_continue_across_history_pages() {
        let mut graph = Graph::default();
        let first = graph.append(&[
            commit("merge", &["left", "right"]),
            commit("left", &["base"]),
        ]);
        let second = graph.append(&[commit("right", &["base"]), commit("base", &[])]);
        assert_eq!(
            first[0]
                .outgoing
                .iter()
                .map(|edge| (edge.from, edge.to))
                .collect::<Vec<_>>(),
            vec![(0, 0), (0, 1)]
        );
        assert_eq!(second[0].lane, 1);
        assert_eq!(
            second[0]
                .outgoing
                .iter()
                .map(|edge| (edge.from, edge.to))
                .collect::<Vec<_>>(),
            vec![(1, 0)]
        );
        assert!(graph.lanes.is_empty());
    }

    #[test]
    fn graph_colors_follow_the_reference_java_hash_and_hsb_conversion() {
        assert_eq!(reference_color_id("master"), -1081267614);
        assert_eq!(reference_color(reference_color_id("master")), 0x66993d);
        assert_eq!(reference_color(2), 0x573d99);
    }

    #[test]
    fn projected_styles_reach_their_nodes_and_do_not_mutate_commit_parents() {
        let commits = [commit("merge", &["hidden", "base"]), commit("base", &[])];
        let parents = [
            vec![
                Parent {
                    id: "base".into(),
                    dotted: false,
                },
                Parent {
                    id: "base".into(),
                    dotted: true,
                },
            ],
            vec![],
        ];
        let mut graph = Graph::default();
        let first = graph.append_projected(&commits[..1], Some(&parents[..1]));
        assert!(first[0].arriving.is_empty());
        assert_eq!(
            first[0]
                .outgoing
                .iter()
                .map(|edge| edge.dotted)
                .collect::<Vec<_>>(),
            [false, true]
        );
        let last = graph.append_projected(&commits[1..], Some(&parents[1..]));
        assert_eq!(last[0].arriving.len(), 2);
        assert!(last[0].incoming.is_empty() && last[0].outgoing.is_empty());
        assert!(graph.lanes.is_empty());
        assert_eq!(commits[0].parents, ["hidden", "base"]);
    }
}
