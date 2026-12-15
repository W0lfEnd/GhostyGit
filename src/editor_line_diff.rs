// Adapts Rebased Diff, MyersLCS, Reindexer, PatienceIntLCS, and UniqueLCS.
// Copyright 2000-2025 JetBrains s.r.o. and contributors. Apache-2.0.
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

fn threshold(n: usize) -> i32 {
    (20_000 + 10 * (n as f64).sqrt() as usize).min(n) as i32
}

struct Myers<'a> {
    before: &'a [(usize, &'a str)],
    after: &'a [(usize, &'a str)],
    forward: Vec<i32>,
    backward: Vec<i32>,
    equal_before: Vec<bool>,
    equal_after: Vec<bool>,
}

impl Myers<'_> {
    fn forward_match(&self, x: usize, y: usize, maximum: usize) -> usize {
        let maximum = maximum
            .min(self.before.len().saturating_sub(x))
            .min(self.after.len().saturating_sub(y));
        (0..maximum)
            .take_while(|i| self.before[x + i].1 == self.after[y + i].1)
            .count()
    }
    fn backward_match(&self, x: i32, y: i32, maximum: i32) -> i32 {
        let maximum = maximum.min(x + 1).min(y + 1).max(0);
        (0..maximum)
            .take_while(|i| self.before[(x - i) as usize].1 == self.after[(y - i) as usize].1)
            .count() as i32
    }
    fn execute(&mut self, a: i32, b: i32, c: i32, e: i32, estimate: i32, fail: bool) -> bool {
        if a == b || c == e {
            return true;
        }
        let n = b - a;
        let m = e - c;
        self.forward[(m + 1) as usize] = 0;
        self.backward[(m + 1) as usize] = 0;
        let mut middle = None;
        'search: for d in 0..=(estimate + 1) / 2 {
            let left = m + (-d).max(-m + ((d ^ m) & 1));
            let right = m + d.min(n - ((d ^ n) & 1));
            for k in (left..=right).step_by(2) {
                let i = k as usize;
                let mut x = if k == left || k != right && self.forward[i - 1] < self.forward[i + 1]
                {
                    self.forward[i + 1]
                } else {
                    self.forward[i - 1] + 1
                };
                let y = x - k + m;
                x += self.forward_match(
                    (a + x) as usize,
                    (c + y) as usize,
                    (n - x).min(m - y) as usize,
                ) as i32;
                self.forward[i] = x;
            }
            if (n - m) % 2 != 0 {
                for k in (left..=right).step_by(2) {
                    if n - (d - 1) <= k
                        && k <= n + (d - 1)
                        && self.forward[k as usize] + self.backward[(m + n - k) as usize] >= n
                    {
                        middle = Some((self.forward[k as usize], k, 2 * d - 1));
                        break 'search;
                    }
                }
            }
            for k in (left..=right).step_by(2) {
                let i = k as usize;
                let mut x =
                    if k == left || k != right && self.backward[i - 1] < self.backward[i + 1] {
                        self.backward[i + 1]
                    } else {
                        self.backward[i - 1] + 1
                    };
                let y = x - k + m;
                x += self.backward_match(b - 1 - x, e - 1 - y, (n - x).min(m - y));
                self.backward[i] = x;
            }
            if (n - m) % 2 == 0 {
                for k in (left..=right).step_by(2) {
                    if n - d <= k
                        && k <= n + d
                        && self.forward[(n + m - k) as usize] + self.backward[k as usize] >= n
                    {
                        middle = Some((n - self.backward[k as usize], n + m - k, 2 * d));
                        break 'search;
                    }
                }
            }
        }
        let Some((x, k, distance)) = middle else {
            return !fail;
        };
        if distance > 1 {
            let y = x - k + m;
            let first_distance = (distance + 1) / 2;
            if x > 0 && y > 0 && !self.execute(a, a + x, c, c + y, first_distance, fail) {
                return false;
            }
            if a + x < b
                && c + y < e
                && !self.execute(a + x, b, c + y, e, distance - first_distance, fail)
            {
                return false;
            }
        } else {
            let mut x = a as usize;
            let mut y = c as usize;
            while x < b as usize && y < e as usize {
                let count = self.forward_match(x, y, (b as usize - x).min(e as usize - y));
                if count > 0 {
                    self.equal_before[x..x + count].fill(true);
                    self.equal_after[y..y + count].fill(true);
                    x += count;
                    y += count;
                } else if n > m {
                    x += 1;
                } else {
                    y += 1;
                }
            }
        }
        true
    }

    fn unique(&self, a: usize, b: usize, c: usize, e: usize) -> Vec<(usize, usize)> {
        let mut occurrences = HashMap::new();
        for (i, item) in self.before.iter().enumerate().take(b).skip(a) {
            occurrences
                .entry(item.1)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(i));
        }
        let mut matching = vec![None; b - a];
        for (j, item) in self.after.iter().enumerate().take(e).skip(c) {
            if let Some(Some(i)) = occurrences.get(item.1).copied() {
                if matching[i - a].is_none() {
                    matching[i - a] = Some(j);
                } else {
                    matching[i - a] = None;
                    occurrences.insert(item.1, None);
                }
            }
        }
        let mut sequence = Vec::new();
        let mut last = Vec::new();
        let mut predecessor = vec![None; b - a];
        for (index, item) in matching.iter().enumerate() {
            let Some(value) = item else {
                continue;
            };
            let position = sequence.partition_point(|v| v < value);
            predecessor[index] = position.checked_sub(1).map(|i| last[i]);
            if position == sequence.len() {
                sequence.push(*value);
                last.push(index);
            } else {
                sequence[position] = *value;
                last[position] = index;
            }
        }
        let mut current = last.last().copied();
        let mut result = Vec::with_capacity(sequence.len());
        while let Some(i) = current {
            result.push((a + i, matching[i].unwrap()));
            current = predecessor[i];
        }
        result.reverse();
        result
    }

    fn patience(
        &mut self,
        mut a: usize,
        mut b: usize,
        mut c: usize,
        mut e: usize,
        mut checks: i32,
    ) -> bool {
        let prefix = self.forward_match(a, c, (b - a).min(e - c));
        self.equal_before[a..a + prefix].fill(true);
        self.equal_after[c..c + prefix].fill(true);
        a += prefix;
        c += prefix;
        let suffix =
            self.backward_match(b as i32 - 1, e as i32 - 1, (b - a).min(e - c) as i32) as usize;
        self.equal_before[b - suffix..b].fill(true);
        self.equal_after[e - suffix..e].fill(true);
        b -= suffix;
        e -= suffix;
        if a == b || c == e {
            return true;
        }
        let small = (b - a) * 2 < self.before.len() || (e - c) * 2 < self.after.len();
        if checks == 0 && !small {
            return false;
        }
        checks = (-1).max(checks - 1);
        let anchors = self.unique(a, b, c, e);
        if anchors.is_empty() {
            if checks >= 0 && !small {
                return false;
            }
            return self.execute(
                a as i32,
                b as i32,
                c as i32,
                e as i32,
                threshold(b - a + e - c),
                false,
            );
        }
        for (x, y) in anchors {
            if !self.patience(a, x, c, y, checks) {
                return false;
            }
            self.equal_before[x] = true;
            self.equal_after[y] = true;
            a = x + 1;
            c = y + 1;
        }
        self.patience(a, b, c, e, checks)
    }
}

pub(crate) fn translate(before: &str, after: &str, line: usize) -> Option<usize> {
    let before_count = before.split('\n').count();
    let after_count = after.split('\n').count();
    let prefix = before
        .split('\n')
        .zip(after.split('\n'))
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = before
        .rsplit('\n')
        .take(before_count - prefix)
        .zip(after.rsplit('\n').take(after_count - prefix))
        .take_while(|(a, b)| a == b)
        .count();
    if line < prefix {
        return Some(line);
    }
    let n = before_count - prefix - suffix;
    let m = after_count - prefix - suffix;
    if line >= prefix + n {
        return Some(line - n + m);
    }
    if n == 0 || m == 0 {
        return Some(prefix + (line - prefix).min(m));
    }
    let matches = matching(
        before.split('\n').skip(prefix).take(n).enumerate(),
        after.split('\n').skip(prefix).take(m).enumerate(),
    )?;
    let mut x = 0;
    let mut y = 0;
    for (next_x, next_y) in matches.into_iter().chain([(n, m)]) {
        if line - prefix < next_x {
            return Some(prefix + y + (line - prefix - x).min(next_y - y));
        }
        if line - prefix == next_x {
            return Some(prefix + next_y);
        }
        x = next_x + 1;
        y = next_y + 1;
    }
    unreachable!()
}

pub(crate) fn matching<'a>(
    first: impl Iterator<Item = (usize, &'a str)>,
    second: impl Iterator<Item = (usize, &'a str)> + Clone,
) -> Option<Vec<(usize, usize)>> {
    let needed: HashSet<_> = second.clone().map(|(_, text)| text).collect();
    let first: Vec<_> = first.filter(|(_, text)| needed.contains(text)).collect();
    if first.is_empty() {
        return Some(Vec::new());
    }
    let needed: HashSet<_> = first.iter().map(|(_, s)| *s).collect();
    let second: Vec<_> = second.filter(|(_, text)| needed.contains(text)).collect();
    let total = first.len() + second.len();
    let mut myers = Myers {
        before: &first,
        after: &second,
        forward: vec![0; total + 1],
        backward: vec![0; total + 1],
        equal_before: vec![false; first.len()],
        equal_after: vec![false; second.len()],
    };
    if !myers.execute(
        0,
        first.len() as i32,
        0,
        second.len() as i32,
        threshold(total),
        true,
    ) {
        myers.equal_before.fill(false);
        myers.equal_after.fill(false);
        if !myers.patience(0, first.len(), 0, second.len(), 2) {
            return None;
        }
    }
    Some(
        first
            .iter()
            .zip(&myers.equal_before)
            .filter_map(|((i, _), equal)| equal.then_some(*i))
            .zip(
                second
                    .iter()
                    .zip(&myers.equal_after)
                    .filter_map(|((i, _), equal)| equal.then_some(*i)),
            )
            .collect(),
    )
}

/// Ignore whitespace for alignment, then restore differences in the original lines.
/// Rebased's ByLineRt also anchors on lines with more than three non-space characters.
pub(crate) fn change_blocks(lines: [&[&str]; 2]) -> Option<Vec<crate::diff_scroll::Block>> {
    let [left, right] = lines.map(|side| {
        side.iter()
            .map(|&line| {
                if line.contains(char::is_whitespace) {
                    Cow::Owned(
                        line.chars()
                            .filter(|ch| !ch.is_whitespace())
                            .collect::<String>(),
                    )
                } else {
                    Cow::Borrowed(line)
                }
            })
            .collect::<Vec<_>>()
    });
    let important = |(_, line): &(usize, &str)| line.chars().take(4).count() == 4;
    let anchors = matching(
        left.iter().map(Cow::as_ref).enumerate().filter(important),
        right.iter().map(Cow::as_ref).enumerate().filter(important),
    )?;
    let [mut previous_anchor, mut start] = [[0, 0]; 2];
    let mut changes = Vec::new();
    let mut equal = |a, b| {
        if lines[0][a] == lines[1][b] {
            if start != [a, b] {
                changes.push(crate::diff_scroll::Block { start, end: [a, b] });
            }
            start = [a + 1, b + 1];
        }
    };
    for (a, b) in anchors.into_iter().chain([(left.len(), right.len())]) {
        let [x, y] = previous_anchor;
        for (i, j) in matching(
            (x..a).zip(left[x..a].iter().map(Cow::as_ref)),
            (y..b).zip(right[y..b].iter().map(Cow::as_ref)),
        )? {
            equal(i, j);
        }
        if a < left.len() {
            equal(a, b);
            previous_anchor = [a + 1, b + 1];
        }
    }
    let end = [left.len(), right.len()];
    if start != end {
        changes.push(crate::diff_scroll::Block { start, end });
    }
    Some(changes)
}
