use crate::{
    git::{Commit, GitError, LOG_PAGE_SIZE},
    graph::{Edge, Graph, GraphRow, Parent},
};
use std::{
    collections::{HashSet, VecDeque},
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::Arc,
};

const CACHE_BYTES: usize = 4 * 1024 * 1024;
const MAX_RECORD_BYTES: usize = 16 * 1024 * 1024;

pub struct Relative {
    pub row: usize,
    pub id: String,
    pub description: Option<Commit>,
}

impl Relative {
    pub(crate) fn new(row: usize, id: String) -> Self {
        Self {
            row,
            id,
            description: None,
        }
    }
}

pub struct Page {
    pub offset: usize,
    pub commits: Vec<Commit>,
    pub graph: Vec<GraphRow>,
}

impl Page {
    pub fn graph_lanes(&self) -> usize {
        self.graph
            .iter()
            .flat_map(|g| {
                std::iter::once(g.lane + 1).chain(
                    g.incoming
                        .iter()
                        .chain(&g.arriving)
                        .chain(&g.outgoing)
                        .map(|edge| edge.from.max(edge.to) + 1),
                )
            })
            .max()
            .unwrap_or(1)
    }

    pub fn allocated_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.commits.capacity() * std::mem::size_of::<Commit>()
            + self.graph.capacity() * std::mem::size_of::<GraphRow>()
            + self
                .commits
                .iter()
                .map(|c| {
                    c.id.capacity()
                        + c.author.capacity()
                        + c.email.capacity()
                        + c.date.capacity()
                        + c.subject.capacity()
                        + c.decorations.capacity()
                        + c.parents.capacity() * std::mem::size_of::<String>()
                        + c.parents.iter().map(String::capacity).sum::<usize>()
                })
                .sum::<usize>()
            + self
                .graph
                .iter()
                .map(|g| {
                    (g.incoming.capacity() + g.arriving.capacity() + g.outgoing.capacity())
                        * std::mem::size_of::<Edge>()
                })
                .sum::<usize>()
    }
}

#[derive(Default)]
pub struct Cache {
    pages: VecDeque<Arc<Page>>,
    bytes: usize,
    pub loaded: usize,
    pub has_more: bool,
    pub graph_lanes: usize,
}

impl Cache {
    pub fn get(&self, index: usize) -> Option<(&Commit, &GraphRow)> {
        self.pages
            .iter()
            .find(|p| index >= p.offset && index - p.offset < p.commits.len())
            .map(|p| (&p.commits[index - p.offset], &p.graph[index - p.offset]))
    }
    pub fn position(&self, predicate: impl Fn(&Commit) -> bool) -> Option<usize> {
        self.pages
            .iter()
            .filter_map(|page| {
                page.commits
                    .iter()
                    .position(&predicate)
                    .map(|index| page.offset + index)
            })
            .min()
    }
    pub fn contains_page(&self, offset: usize) -> bool {
        self.pages.iter().any(|p| p.offset == offset)
    }
    pub fn retained_bytes(&self) -> usize {
        self.bytes
    }
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
    pub fn insert(&mut self, page: Arc<Page>) {
        if let Some(position) = self.pages.iter().position(|p| p.offset == page.offset) {
            let old = self.pages.remove(position).expect("cached page");
            self.bytes -= old.allocated_bytes();
        }
        self.graph_lanes = self.graph_lanes.max(page.graph_lanes());
        let bytes = page.allocated_bytes();
        while self.pages.len() >= 8 || self.bytes + bytes > CACHE_BYTES && !self.pages.is_empty() {
            let old = self.pages.pop_front().expect("cached page");
            self.bytes -= old.allocated_bytes();
        }
        self.bytes += bytes;
        self.pages.push_back(page);
    }
    pub fn touch_range(&mut self, range: std::ops::Range<usize>) {
        let mut index = 0;
        let count = self.pages.len();
        for _ in 0..count {
            if self.pages[index].offset < range.end
                && self.pages[index].offset + self.pages[index].commits.len() > range.start
            {
                let page = self.pages.remove(index).expect("cached page");
                self.pages.push_back(page);
            } else {
                index += 1;
            }
        }
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

pub struct Store {
    file: Option<File>,
    path: PathBuf,
    offsets: Vec<(u64, u32)>,
    graph: Graph,
    pub loaded: usize,
    pub has_more: bool,
}

impl Store {
    /// Get neighbors already written to the plain log. Return None when older pages may contain a parent.
    pub(crate) fn direct_relatives(
        &mut self,
        row: usize,
        id: &str,
        parent: bool,
    ) -> Result<Option<Vec<Relative>>, GitError> {
        let source_offset = row / LOG_PAGE_SIZE * LOG_PAGE_SIZE;
        let source = self.read(source_offset)?;
        let commit = source
            .commits
            .get(row - source_offset)
            .filter(|item| item.id == id)
            .ok_or_else(|| GitError("The selected commit moved. Try the action again.".into()))?;
        let mut parents: HashSet<_> = commit.parents.iter().map(String::as_str).collect();
        if parent && parents.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let range = if parent { row + 1..self.loaded } else { 0..row };
        let start = range.start / LOG_PAGE_SIZE * LOG_PAGE_SIZE;
        let mut result = Vec::new();
        for offset in (start..range.end).step_by(LOG_PAGE_SIZE) {
            if crate::cancellation::Cancellation::current()
                .is_some_and(|scope| scope.is_cancelled())
            {
                return Err(GitError("The history navigation was cancelled.".into()));
            }
            let page = if offset == source.offset {
                source.clone()
            } else {
                self.read(offset)?
            };
            let first = range.start.saturating_sub(offset);
            let end = (range.end - offset).min(page.commits.len());
            for (index, target) in page.commits[first.min(end)..end].iter().enumerate() {
                let matches = if parent {
                    parents.remove(target.id.as_str())
                } else {
                    target.parents.iter().any(|value| value == id)
                };
                if matches {
                    result.push(Relative::new(offset + first + index, target.id.clone()));
                    if parent && parents.is_empty() {
                        return Ok(Some(result));
                    }
                }
            }
        }
        Ok((!parent || !self.has_more).then_some(result))
    }

    pub fn new() -> Result<Self, GitError> {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rustgit-history-{}-{unique}.cache",
            std::process::id()
        ));
        let file = crate::temporary::create(&path)?;
        Ok(Self {
            file: Some(file),
            path,
            offsets: Vec::new(),
            graph: Graph::default(),
            loaded: 0,
            has_more: false,
        })
    }
    pub fn append(&mut self, commits: Vec<Commit>, has_more: bool) -> Result<Arc<Page>, GitError> {
        self.append_projected(commits, has_more, None)
    }
    pub fn append_projected(
        &mut self,
        commits: Vec<Commit>,
        has_more: bool,
        parents: Option<&[Vec<Parent>]>,
    ) -> Result<Arc<Page>, GitError> {
        if commits.len() > LOG_PAGE_SIZE || !self.loaded.is_multiple_of(LOG_PAGE_SIZE) {
            return Err(GitError("Invalid history page boundary.".into()));
        }
        if parents.is_some_and(|parents| parents.len() != commits.len()) {
            return Err(GitError("Invalid parent list in the history page.".into()));
        }
        let page = Arc::new(Page {
            offset: self.loaded,
            graph: self.graph.append_projected(&commits, parents),
            commits,
        });
        let mut buffer = Vec::new();
        encode_page(&page, &mut buffer);
        if buffer.len() > MAX_RECORD_BYTES {
            return Err(GitError("The history page exceeds its cache limit.".into()));
        }
        let file = self.file.as_mut().expect("history file");
        let offset = file.seek(SeekFrom::End(0))?;
        file.write_all(&buffer)?;
        self.offsets.push((offset, buffer.len() as u32));
        self.loaded += page.commits.len();
        self.has_more = has_more;
        Ok(page)
    }
    pub fn read(&mut self, offset: usize) -> Result<Arc<Page>, GitError> {
        if !offset.is_multiple_of(LOG_PAGE_SIZE) {
            return Err(GitError("Invalid history page offset.".into()));
        }
        let (position, length) = *self
            .offsets
            .get(offset / LOG_PAGE_SIZE)
            .ok_or_else(|| GitError("The history page is not loaded.".into()))?;
        let file = self.file.as_mut().expect("history file");
        file.seek(SeekFrom::Start(position))?;
        let mut buffer = vec![0; length as usize];
        file.read_exact(&mut buffer)?;
        Ok(Arc::new(decode_page(&buffer)?))
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.path);
    }
}

fn number(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&(n as u32).to_le_bytes());
}
fn string(out: &mut Vec<u8>, value: &str) {
    number(out, value.len());
    out.extend_from_slice(value.as_bytes());
}
fn edges(out: &mut Vec<u8>, values: &[Edge]) {
    number(out, values.len());
    for edge in values {
        number(out, edge.from);
        number(out, edge.to);
        out.extend_from_slice(&edge.color.to_le_bytes());
        out.push(u8::from(edge.dotted));
    }
}
fn encode_page(page: &Page, out: &mut Vec<u8>) {
    number(out, page.offset);
    number(out, page.commits.len());
    for (commit, graph) in page.commits.iter().zip(&page.graph) {
        for value in [
            &commit.id,
            &commit.author,
            &commit.email,
            &commit.date,
            &commit.subject,
            &commit.decorations,
        ] {
            string(out, value);
        }
        number(out, commit.parents.len());
        for parent in &commit.parents {
            string(out, parent);
        }
        number(out, graph.lane);
        out.extend_from_slice(&graph.color.to_le_bytes());
        out.push(u8::from(graph.head));
        edges(out, &graph.incoming);
        edges(out, &graph.arriving);
        edges(out, &graph.outgoing);
    }
}

struct Decoder<'a>(&'a [u8]);
impl<'a> Decoder<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], GitError> {
        if count > self.0.len() {
            return Err(GitError(
                "The history cache is incomplete. Refresh the log.".into(),
            ));
        }
        let (value, rest) = self.0.split_at(count);
        self.0 = rest;
        Ok(value)
    }
    fn number(&mut self) -> Result<usize, GitError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("four bytes")) as usize)
    }
    fn string(&mut self) -> Result<String, GitError> {
        let count = self.number()?;
        String::from_utf8(self.take(count)?.to_vec()).map_err(|_| {
            GitError("The history cache contains invalid text. Refresh the log.".into())
        })
    }
    fn edges(&mut self) -> Result<Vec<Edge>, GitError> {
        let count = self.number()?;
        if count > self.0.len() / 13 {
            return Err(GitError(
                "The history cache contains invalid graph data. Refresh the log.".into(),
            ));
        }
        (0..count)
            .map(|_| {
                Ok(Edge {
                    from: self.number()?,
                    to: self.number()?,
                    color: self.number()? as u32 as i32,
                    dotted: self.take(1)?[0] != 0,
                })
            })
            .collect()
    }
}

fn decode_page(bytes: &[u8]) -> Result<Page, GitError> {
    let mut decoder = Decoder(bytes);
    let offset = decoder.number()?;
    let count = decoder.number()?;
    if count > LOG_PAGE_SIZE {
        return Err(GitError(
            "The history cache contains an invalid page size.".into(),
        ));
    }
    let mut commits = Vec::with_capacity(count);
    let mut graph = Vec::with_capacity(count);
    for _ in 0..count {
        let (id, author, email, date, subject, decorations) = (
            decoder.string()?,
            decoder.string()?,
            decoder.string()?,
            decoder.string()?,
            decoder.string()?,
            decoder.string()?,
        );
        let parents = decoder.number()?;
        if parents > decoder.0.len() / 4 {
            return Err(GitError(
                "The history cache contains an invalid parent list.".into(),
            ));
        }
        let parents = (0..parents)
            .map(|_| decoder.string())
            .collect::<Result<Vec<_>, _>>()?;
        commits.push(Commit {
            id,
            parents,
            author,
            email,
            date,
            subject,
            decorations,
        });
        graph.push(GraphRow {
            lane: decoder.number()?,
            color: decoder.number()? as u32 as i32,
            head: decoder.take(1)?[0] != 0,
            incoming: decoder.edges()?,
            arriving: decoder.edges()?,
            outgoing: decoder.edges()?,
        });
    }
    if !decoder.0.is_empty() {
        return Err(GitError("The history cache contains trailing data.".into()));
    }
    Ok(Page {
        offset,
        commits,
        graph,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn commits(offset: usize) -> Vec<Commit> {
        (offset..offset + LOG_PAGE_SIZE)
            .map(|i| Commit {
                id: format!("{i:040x}"),
                parents: vec![format!("{:040x}", i + 1)],
                subject: format!("Зміна {i} 🚀 {}", "text ".repeat(30)),
                author: "Test".into(),
                decorations: if i == 0 {
                    "HEAD -> master".into()
                } else {
                    String::new()
                },
                ..Default::default()
            })
            .collect()
    }
    #[test]
    fn evicted_pages_restore_identical_text_and_graph_from_disk() {
        let mut store = Store::new().unwrap();
        let path = store.path.clone();
        let mut cache = Cache::default();
        let first = store.append(commits(0), true).unwrap();
        let color = first.graph[0].color;
        cache.insert(first);
        for offset in (LOG_PAGE_SIZE..50_000).step_by(LOG_PAGE_SIZE) {
            cache.insert(store.append(commits(offset), true).unwrap());
        }
        assert!(cache.get(0).is_none());
        assert!(cache.retained_bytes() <= CACHE_BYTES);
        assert!(cache.pages.len() <= 8);
        let page = store.read(0).unwrap();
        assert!(page.commits[0].subject.starts_with("Зміна 0 🚀"));
        assert_eq!(page.graph[0].color, color);
        assert_eq!(page.graph[1].incoming, Vec::new());
        cache.insert(page);
        assert!(cache.get(0).is_some());
        drop(store);
        assert!(!path.exists());
    }

    #[test]
    fn direct_relatives_distinguish_off_page_parents_and_read_older_cached_children() {
        let mut store = Store::new().unwrap();
        store.append(commits(0), true).unwrap();
        let boundary = LOG_PAGE_SIZE - 1;
        let last = format!("{boundary:040x}");
        assert!(
            store
                .direct_relatives(boundary, &last, true)
                .unwrap()
                .is_none()
        );
        store.append(commits(LOG_PAGE_SIZE), false).unwrap();
        let parent = store
            .direct_relatives(boundary, &last, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            parent.iter().map(|row| row.row).collect::<Vec<_>>(),
            [LOG_PAGE_SIZE]
        );
        let child = store
            .direct_relatives(parent[0].row, &parent[0].id, false)
            .unwrap()
            .unwrap();
        assert_eq!(child[0].row, boundary);
        assert_eq!(child[0].id, last);
        assert!(
            store
                .direct_relatives(boundary, &parent[0].id, true)
                .is_err()
        );
    }
    #[test]
    fn cache_touch_retains_the_visible_page_when_another_page_arrives() {
        let mut store = Store::new().unwrap();
        let mut cache = Cache::default();
        for offset in (0..8 * LOG_PAGE_SIZE).step_by(LOG_PAGE_SIZE) {
            cache.insert(store.append(commits(offset), true).unwrap());
        }
        cache.touch_range(0..30);
        cache.insert(store.append(commits(8 * LOG_PAGE_SIZE), true).unwrap());
        assert!(cache.get(0).is_some());
        assert!(cache.get(LOG_PAGE_SIZE).is_none());
    }
    #[test]
    fn malformed_cache_records_fail_without_unbounded_allocation() {
        assert!(decode_page(&[255; 32]).is_err());
        let mut buffer = Vec::new();
        number(&mut buffer, 0);
        number(&mut buffer, 1);
        number(&mut buffer, usize::MAX);
        assert!(decode_page(&buffer).is_err());
    }

    #[test]
    fn long_commit_messages_exercise_the_byte_limit_before_the_page_limit() {
        let mut store = Store::new().unwrap();
        let mut cache = Cache::default();
        for offset in (0..LOG_PAGE_SIZE * 10).step_by(LOG_PAGE_SIZE) {
            let mut page = commits(offset);
            for commit in &mut page {
                commit.subject = "x".repeat(5_000);
            }
            cache.insert(store.append(page, true).unwrap());
            assert!(cache.retained_bytes() <= CACHE_BYTES);
        }
        assert!(cache.pages.len() < 8);
        assert!(store.read(0).unwrap().commits[0].subject.len() == 5_000);
    }
}
