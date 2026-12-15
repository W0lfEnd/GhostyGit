use crate::{
    cancellation::Cancellation,
    git::{GitError, Repository},
    graph::Parent,
    log_filter::GraphOptions,
    log_projection::Projection,
    log_sort::Graph,
};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::HashSet,
    ffi::OsString,
    fs::File,
    io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering as AtomicOrdering},
    },
};

type Result<T> = std::result::Result<T, GitError>;
type Oid = [u8; 32];

pub(crate) struct Order {
    file: Temporary,
    count: usize,
    oid_bytes: usize,
    pages: Vec<u64>,
}

pub(crate) struct Page {
    pub(crate) input: String,
    pub(crate) parents: Vec<Vec<Parent>>,
    pub(crate) more: bool,
}

pub(crate) struct Plan {
    key: Key,
    cache: Cache,
}

#[derive(Clone, PartialEq, Eq)]
struct Key {
    root: PathBuf,
    revisions: Vec<String>,
    heads: Vec<HeadRef>,
    rewrites: Rewrites,
}

#[derive(Clone, Default)]
pub(crate) struct Cache(Arc<Mutex<Option<Arc<Catalog>>>>);

impl Cache {
    pub(crate) fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Rewrites {
    shallow: [u8; 32],
    grafts: [u8; 32],
    replacements: [u8; 32],
}

impl Plan {
    pub(crate) fn new(repo: &Repository, revisions: Vec<String>) -> Result<Self> {
        let (heads, replacements) = head_refs(repo)?;
        Ok(Self {
            key: Key {
                root: repo.root.clone(),
                revisions,
                heads,
                rewrites: Rewrites::new(repo, replacements)?,
            },
            cache: Cache::default(),
        })
    }

    pub(crate) fn with_cache(mut self, cache: &Cache) -> Self {
        self.cache = cache.clone();
        self
    }

    fn catalog(&self, repo: &Repository) -> Result<Arc<Catalog>> {
        let mut cached = self.cache.0.lock().map_err(|_| invalid())?;
        if let Some(catalog) = cached.as_ref().filter(|catalog| catalog.key == self.key) {
            if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                crate::diagnostic!(
                    "LOG_GRAPH_CACHE event=hit nodes={} bytes={}",
                    catalog.ids()?.len(),
                    catalog.arrays.map.len()
                );
            }
            return Ok(catalog.clone());
        }
        let catalog = Arc::new(Catalog::build(repo, &self.key)?);
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            crate::diagnostic!(
                "LOG_GRAPH_CACHE event=build nodes={} bytes={}",
                catalog.ids()?.len(),
                catalog.arrays.map.len()
            );
        }
        *cached = Some(catalog.clone());
        Ok(catalog)
    }
}

impl Rewrites {
    fn new(repo: &Repository, replacements: [u8; 32]) -> Result<Self> {
        let output = repo.run(
            [
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "shallow",
                "--git-path",
                "info/grafts",
            ],
            None,
            64 * 1024,
        )?;
        let text = std::str::from_utf8(&output.stdout).map_err(|_| invalid())?;
        let paths: Vec<_> = text.lines().collect();
        if output.truncated || paths.len() != 2 {
            return Err(invalid());
        }
        Ok(Self {
            shallow: file_digest(Path::new(paths[0]))?,
            grafts: file_digest(Path::new(paths[1]))?,
            replacements,
        })
    }
}

fn file_digest(path: &Path) -> Result<[u8; 32]> {
    let mut digest = Sha256::new();
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(digest.finalize().into());
        }
        Err(error) => return Err(error.into()),
    };
    let mut bytes = [0; 64 * 1024];
    loop {
        cancelled()?;
        let count = file.read(&mut bytes)?;
        if count == 0 {
            break;
        }
        digest.update(&bytes[..count]);
    }
    Ok(digest.finalize().into())
}

/// One immutable process-owned file backs all compact arrays.
/// The mapping drops before Temporary closes and removes the file.
struct Arrays {
    map: memmap2::Mmap,
    sections: Vec<Range<usize>>,
    _file: Temporary,
}

impl Arrays {
    fn new(arrays: &[&[u8]]) -> Result<Self> {
        let mut file = Temporary::new()?;
        let mut writer = BufWriter::new(file.file()?);
        writer.write_all(b"RGGRAPH1")?;
        let mut sections = Vec::with_capacity(arrays.len());
        let mut position = 8usize;
        for &array in arrays {
            cancelled()?;
            let padding = (8 - position % 8) % 8;
            writer.write_all(&[0; 7][..padding])?;
            position = position.checked_add(padding).ok_or_else(invalid)?;
            let end = position.checked_add(array.len()).ok_or_else(invalid)?;
            sections.push(position..end);
            writer.write_all(array)?;
            position = end;
        }
        writer.flush()?;
        drop(writer);
        // SAFETY: This unique file has no external writer. This module never
        // changes or truncates the file after mapping. Arrays owns its lifetime.
        let map = unsafe { memmap2::MmapOptions::new().map(&*file.file()?)? };
        Ok(Self {
            map,
            sections,
            _file: file,
        })
    }

    fn at<T: bytemuck::Pod>(&self, section: usize) -> Result<&[T]> {
        let bytes = self
            .map
            .get(self.sections.get(section).ok_or_else(invalid)?.clone())
            .ok_or_else(invalid)?;
        bytemuck::try_cast_slice(bytes).map_err(|_| invalid())
    }
}

struct Catalog {
    key: Key,
    arrays: Arrays,
    oid_bytes: usize,
    bek: Mutex<Option<Arc<Arrays>>>,
}

impl Catalog {
    fn build(repo: &Repository, key: &Key) -> Result<Self> {
        let mut metadata = Temporary::new()?;
        let tips = key.revisions.join("\n") + "\n";
        repo.spool(
            ["log", "--stdin", "--date-order", "--format=%H %ct %P"],
            tips.as_bytes(),
            metadata.file()?.try_clone()?,
        )?;
        metadata.file()?.rewind()?;
        let mut ids = Vec::new();
        let mut timestamps = Vec::new();
        let mut oid_bytes = 20;
        let mut buffer = Vec::new();
        let mut reader = BufReader::new(metadata.file()?);
        while line(&mut reader, &mut buffer)? {
            cancelled()?;
            let mut fields = buffer.split(|&byte| byte == b' ');
            let id = fields.next().ok_or_else(invalid)?;
            oid_bytes = id.len() / 2;
            ids.push(decode(id)?);
            let stamp = std::str::from_utf8(fields.next().ok_or_else(invalid)?)
                .map_err(|_| invalid())?
                .parse()
                .map_err(|_| invalid())?;
            timestamps.push(stamp);
            if ids.len() >= u32::MAX as usize {
                return Err(GitError(
                    "The history graph exceeds its index limit.".into(),
                ));
            }
        }
        let mut lookup: Vec<_> = (0..ids.len() as u32).collect();
        lookup.sort_unstable_by_key(|&index| ids[index as usize]);
        let find = |id: &Oid| {
            lookup
                .binary_search_by_key(id, |&index| ids[index as usize])
                .ok()
                .map(|index| lookup[index])
        };
        let mut offsets = Vec::with_capacity(ids.len() + 1);
        let mut edges = Vec::new();
        let mut is_head = vec![true; ids.len()];
        offsets.push(0);
        metadata.file()?.rewind()?;
        let mut reader = BufReader::new(metadata.file()?);
        while line(&mut reader, &mut buffer)? {
            cancelled()?;
            for parent in buffer
                .split(|&byte| byte == b' ')
                .skip(2)
                .filter(|value| !value.is_empty())
            {
                if let Some(parent) = find(&decode(parent)?) {
                    edges.push(parent);
                    is_head[parent as usize] = false;
                }
            }
            offsets.push(u32::try_from(edges.len()).map_err(|_| invalid())?);
        }
        drop(metadata);
        let mut preferred = vec![None; ids.len()];
        for (rank, reference) in key.heads.iter().enumerate() {
            if let Some(index) = find(&reference.id) {
                preferred[index as usize].get_or_insert(rank);
                if reference.branch {
                    is_head[index as usize] = true;
                }
            }
        }
        let mut heads: Vec<_> = is_head
            .iter()
            .enumerate()
            .filter_map(|(index, &head)| head.then_some(index as u32))
            .collect();
        heads.sort_by(
            |&a, &b| match (preferred[a as usize], preferred[b as usize]) {
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => a.cmp(&b),
            },
        );
        drop(preferred);
        drop(is_head);
        let graph = Graph::new(timestamps, offsets, edges)?;

        let (_, replacements) = head_refs(repo)?;
        if Rewrites::new(repo, replacements)? != key.rewrites {
            return Err(GitError("The history changed. Refresh the log.".into()));
        }
        let data = graph.slices();
        let arrays = Arrays::new(&[
            bytemuck::cast_slice(&ids),
            bytemuck::cast_slice(&lookup),
            bytemuck::cast_slice(&heads),
            bytemuck::cast_slice(data.timestamps),
            bytemuck::cast_slice(data.parent_offsets),
            bytemuck::cast_slice(data.parents),
            bytemuck::cast_slice(data.child_offsets),
            bytemuck::cast_slice(data.children),
        ])?;
        Ok(Self {
            key: key.clone(),
            arrays,
            oid_bytes,
            bek: Mutex::new(None),
        })
    }

    fn ids(&self) -> Result<&[Oid]> {
        self.arrays.at(0)
    }
    fn lookup(&self) -> Result<&[u32]> {
        self.arrays.at(1)
    }
    fn heads(&self) -> Result<&[u32]> {
        self.arrays.at(2)
    }
    fn graph(&self) -> Result<Graph<'_>> {
        Ok(Graph::borrowed(crate::log_sort::Slices {
            timestamps: self.arrays.at(3)?,
            parent_offsets: self.arrays.at(4)?,
            parents: self.arrays.at(5)?,
            child_offsets: self.arrays.at(6)?,
            children: self.arrays.at(7)?,
        }))
    }
    fn bek(&self) -> Result<Arc<Arrays>> {
        let mut stored = self.bek.lock().map_err(|_| invalid())?;
        if let Some(order) = &*stored {
            if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                crate::diagnostic!(
                    "LOG_GRAPH_ORDER event=hit nodes={}",
                    order.at::<u32>(0)?.len()
                );
            }
            return Ok(order.clone());
        }
        let order = self.graph()?.bek_order(self.heads()?)?;
        let arrays = Arc::new(Arrays::new(&[bytemuck::cast_slice(&order)])?);
        *stored = Some(arrays.clone());
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            crate::diagnostic!("LOG_GRAPH_ORDER event=build nodes={}", order.len());
        }
        Ok(arrays)
    }
}

impl Order {
    pub(crate) fn linear(repo: &Repository, input: &[u8]) -> Result<Self> {
        let mut metadata = Temporary::new()?;
        repo.spool(
            ["log", "--stdin", "--date-order", "--format=%H %P"],
            input,
            metadata.file()?.try_clone()?,
        )?;
        metadata.file()?.rewind()?;
        let mut reader = BufReader::new(metadata.file()?);
        let mut file = Temporary::new()?;
        let mut writer = BufWriter::new(file.file()?);
        let mut buffer = Vec::new();
        let mut count = 0;
        let mut pages = Vec::new();
        let mut position = 0_u64;
        let mut oid_bytes = 20;
        while line(&mut reader, &mut buffer)? {
            cancelled()?;
            let mut fields = buffer
                .split(|&byte| byte == b' ')
                .filter(|field| !field.is_empty());
            let id = fields.next().ok_or_else(invalid)?;
            let width = id.len() / 2;
            if count == 0 {
                oid_bytes = width;
            }
            if width != oid_bytes {
                return Err(invalid());
            }
            if count % crate::git::LOG_PAGE_SIZE == 0 {
                pages.push(position);
            }
            writer.write_all(&decode(id)?[..oid_bytes])?;
            let parents = u32::try_from(fields.clone().count()).map_err(|_| invalid())?;
            writer.write_all(&parents.to_le_bytes())?;
            for parent in fields {
                if parent.len() != id.len() {
                    return Err(invalid());
                }
                writer.write_all(&decode(parent)?[..oid_bytes])?;
                writer.write_all(&[0])?;
            }
            count += 1;
            position += (oid_bytes + 4 + parents as usize * (oid_bytes + 1)) as u64;
        }
        writer.flush()?;
        drop(writer);
        Ok(Self {
            file,
            count,
            oid_bytes,
            pages,
        })
    }

    pub(crate) fn relatives(
        &mut self,
        row: usize,
        id: &str,
        parent: bool,
    ) -> Result<Vec<crate::history::Relative>> {
        if row >= self.count || id.len() != 2 * self.oid_bytes {
            return Err(invalid());
        }
        let expected = decode(id.as_bytes())?;
        let size = self.oid_bytes;
        let mut parents = HashSet::new();
        self.visit(row..row + 1, |_, oid, edges| {
            if *oid != expected {
                return Err(GitError(
                    "The selected commit moved. Try the action again.".into(),
                ));
            }
            if parent {
                for edge in edges.chunks_exact(size + 1) {
                    let mut target = [0; 32];
                    target[..size].copy_from_slice(&edge[..size]);
                    parents.insert(target);
                }
            }
            Ok(false)
        })?;
        if parent && parents.is_empty() {
            return Ok(Vec::new());
        }
        let mut results = Vec::new();
        let range = if parent { row + 1..self.count } else { 0..row };
        self.visit(range, |index, oid, edges| {
            let matched = if parent {
                parents.remove(oid)
            } else {
                edges
                    .chunks_exact(size + 1)
                    .any(|edge| edge[..size] == expected[..size])
            };
            if matched {
                results.push(crate::history::Relative::new(index, encode(&oid[..size])));
            }
            Ok(!parent || !parents.is_empty())
        })?;
        Ok(results)
    }

    pub(crate) fn row_of(&mut self, id: &str) -> Result<Option<usize>> {
        if self.count == 0 || id.len() != 2 * self.oid_bytes {
            return Ok(None);
        }
        let expected = decode(id.as_bytes())?;
        let mut found = None;
        self.visit(0..self.count, |row, oid, _| {
            if *oid == expected {
                found = Some(row);
            }
            Ok(found.is_none())
        })?;
        Ok(found)
    }

    fn visit(
        &mut self,
        rows: Range<usize>,
        mut visitor: impl FnMut(usize, &Oid, &[u8]) -> Result<bool>,
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let page = rows.start / crate::git::LOG_PAGE_SIZE;
        let offset = self.pages[page];
        let file = self.file.file()?;
        file.seek(SeekFrom::Start(offset))?;
        let mut reader = BufReader::new(file);
        let mut edges = Vec::new();
        for row in page * crate::git::LOG_PAGE_SIZE..rows.end {
            cancelled()?;
            let mut oid = [0; 32];
            reader.read_exact(&mut oid[..self.oid_bytes])?;
            let mut count = [0; 4];
            reader.read_exact(&mut count)?;
            let bytes = (u32::from_le_bytes(count) as usize)
                .checked_mul(self.oid_bytes + 1)
                .filter(|&bytes| bytes <= 4 * 1024 * 1024)
                .ok_or_else(invalid)?;
            if row < rows.start {
                reader.seek_relative(bytes as i64)?;
                continue;
            }
            edges.resize(bytes, 0);
            reader.read_exact(&mut edges)?;
            if !visitor(row, &oid, &edges)? {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn build(
        repo: &Repository,
        plan: &Plan,
        matching: &[OsString],
        input: &[u8],
        mode: GraphOptions,
        selected_heads: Option<&[String]>,
    ) -> Result<Self> {
        let mut matches_file = Temporary::new()?;
        repo.spool(matching, input, matches_file.file()?.try_clone()?)?;
        if matches_file.file()?.metadata()?.len() == 0 {
            return Ok(Self {
                file: Temporary::new()?,
                count: 0,
                oid_bytes: 20,
                pages: Vec::new(),
            });
        }
        let catalog = plan.catalog(repo)?;
        let ids = catalog.ids()?;
        let lookup = catalog.lookup()?;
        let heads = catalog.heads()?;
        let graph = catalog.graph()?;
        let oid_bytes = catalog.oid_bytes;
        let find = |id: &Oid| {
            lookup
                .binary_search_by_key(id, |&index| ids[index as usize])
                .ok()
                .map(|index| lookup[index])
        };
        let bek = if mode == GraphOptions::Bek {
            Some(catalog.bek()?)
        } else {
            None
        };
        let order: Cow<'_, [u32]> = if let Some(bek) = &bek {
            Cow::Borrowed(bek.at(0)?)
        } else {
            Cow::Owned((0..ids.len() as u32).collect())
        };
        matches_file.file()?.rewind()?;
        let mut reader = BufReader::new(matches_file.file()?);
        let mut buffer = Vec::new();
        let mut matches = vec![false; ids.len()];
        while line(&mut reader, &mut buffer)? {
            cancelled()?;
            if let Some(index) = find(&decode(&buffer)?) {
                matches[index as usize] = true;
            }
        }
        drop(matches_file);
        let first_parent_heads = if mode == GraphOptions::FirstParent {
            Some(if let Some(selected) = selected_heads {
                selected
                    .iter()
                    .map(|id| decode(id.as_bytes()))
                    .collect::<Result<Vec<_>>>()?
                    .iter()
                    .filter_map(find)
                    .collect::<Vec<_>>()
            } else {
                heads.to_vec()
            })
        } else {
            None
        };
        let projection =
            Projection::build(&graph, &order, &matches, first_parent_heads.as_deref())?;
        drop(graph);
        drop(matches);
        let mut file = Temporary::new()?;
        let mut writer = BufWriter::new(file.file()?);
        let mut count = 0;
        let mut position = 0u64;
        let mut pages = Vec::new();
        for &index in order.iter() {
            cancelled()?;
            if projection.visible[index as usize] {
                if count % crate::git::LOG_PAGE_SIZE == 0 {
                    pages.push(position);
                }
                writer.write_all(&ids[index as usize][..oid_bytes])?;
                let parents = projection.parents(index);
                writer.write_all(&(parents.len() as u32).to_le_bytes())?;
                for &(parent, dotted) in parents {
                    writer.write_all(&ids[parent as usize][..oid_bytes])?;
                    writer.write_all(&[u8::from(dotted)])?;
                }
                position += (oid_bytes + 4 + parents.len() * (oid_bytes + 1)) as u64;
                count += 1;
            }
        }
        writer.flush()?;
        drop(writer);
        Ok(Self {
            file,
            count,
            oid_bytes,
            pages,
        })
    }

    pub(crate) fn page(&mut self, offset: usize, count: usize) -> Result<Page> {
        if offset >= self.count {
            return Ok(Page {
                input: String::new(),
                parents: Vec::new(),
                more: false,
            });
        }
        let length = count.min(self.count - offset);
        let position = self.pages[offset / crate::git::LOG_PAGE_SIZE];
        self.file.file()?.seek(SeekFrom::Start(position))?;
        let mut reader = BufReader::new(self.file.file()?);
        let mut input = String::with_capacity(length * (self.oid_bytes * 2 + 1));
        let mut parents = Vec::with_capacity(length);
        let skip = offset % crate::git::LOG_PAGE_SIZE;
        for index in 0..skip + length {
            let mut id = [0; 32];
            reader.read_exact(&mut id[..self.oid_bytes])?;
            let mut size = [0; 4];
            reader.read_exact(&mut size)?;
            let size = u32::from_le_bytes(size) as usize;
            if size > 4 * 1024 * 1024 / (self.oid_bytes + 1) {
                return Err(invalid());
            }
            let mut row = Vec::with_capacity(if index >= skip { size } else { 0 });
            if index >= skip {
                input.push_str(&encode(&id[..self.oid_bytes]));
                input.push('\n');
            }
            for _ in 0..size {
                reader.read_exact(&mut id[..self.oid_bytes])?;
                let mut dotted = [0];
                reader.read_exact(&mut dotted)?;
                if index >= skip {
                    row.push(Parent {
                        id: encode(&id[..self.oid_bytes]),
                        dotted: dotted[0] != 0,
                    });
                }
            }
            if index >= skip {
                parents.push(row);
            }
        }
        Ok(Page {
            input,
            parents,
            more: offset + length < self.count,
        })
    }
}

fn encode(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut value = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        value.push(HEX[(byte >> 4) as usize] as char);
        value.push(HEX[(byte & 15) as usize] as char);
    }
    value
}

#[derive(Clone, PartialEq, Eq)]
struct HeadRef {
    id: Oid,
    rank: u8,
    name: Vec<u16>,
    branch: bool,
}
fn head_refs(repo: &Repository) -> Result<(Vec<HeadRef>, [u8; 32])> {
    let output = repo.run(
        [
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(*objectname)%00%(symref)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
            "refs/replace",
        ],
        None,
        4 * 1024 * 1024,
    )?;
    if output.truncated {
        return Err(GitError(
            "The reference list exceeds its memory limit.".into(),
        ));
    }
    let mut refs = Vec::new();
    let mut replacements = Sha256::new();
    for line in output
        .stdout
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let fields: Vec<_> = line.split(|&byte| byte == 0).collect();
        if fields.len() != 4 {
            return Err(invalid());
        }
        let full = std::str::from_utf8(fields[0]).map_err(|_| invalid())?;
        if full.starts_with("refs/replace/") {
            replacements.update(fields[0]);
            replacements.update([0]);
            replacements.update(fields[1]);
            replacements.update([0]);
            continue;
        }
        if !fields[3].is_empty() {
            continue;
        }
        let (rank, name, branch) = if let Some(name) = full.strip_prefix("refs/remotes/") {
            (
                if matches!(name, "origin/main" | "origin/master") {
                    0
                } else {
                    1
                },
                name,
                true,
            )
        } else if let Some(name) = full.strip_prefix("refs/heads/") {
            (
                if matches!(name, "main" | "master") {
                    2
                } else {
                    3
                },
                name,
                true,
            )
        } else if let Some(name) = full.strip_prefix("refs/tags/") {
            (4, name, false)
        } else {
            continue;
        };
        let id = decode(if fields[2].is_empty() {
            fields[1]
        } else {
            fields[2]
        })?;
        refs.push(HeadRef {
            id,
            rank,
            name: name.encode_utf16().collect(),
            branch,
        });
    }
    if let Some(head) =
        repo.run_optional(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"], 4096)?
    {
        refs.push(HeadRef {
            id: decode(head.stdout.trim_ascii())?,
            rank: 6,
            name: "HEAD".encode_utf16().collect(),
            branch: true,
        });
    }
    refs.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| crate::changes::natural_reference(&a.name, &b.name))
    });
    Ok((refs, replacements.finalize().into()))
}

fn decode(text: &[u8]) -> Result<Oid> {
    if !matches!(text.len(), 40 | 64) {
        return Err(invalid());
    }
    let mut id = [0; 32];
    let nibble = |byte: u8| -> Result<u8> {
        match byte {
            b'0'..=b'9' => Ok(byte - b'0'),
            b'a'..=b'f' => Ok(byte - b'a' + 10),
            b'A'..=b'F' => Ok(byte - b'A' + 10),
            _ => Err(invalid()),
        }
    };
    for (target, hex) in id.iter_mut().zip(text.as_chunks::<2>().0) {
        *target = (nibble(hex[0])? << 4) | nibble(hex[1])?;
    }
    Ok(id)
}

fn line(reader: &mut impl BufRead, buffer: &mut Vec<u8>) -> Result<bool> {
    buffer.clear();
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            return Ok(!buffer.is_empty());
        }
        let newline = bytes.iter().position(|&byte| byte == b'\n');
        let count = newline.unwrap_or(bytes.len());
        if buffer.len() + count > 4 * 1024 * 1024 {
            return Err(GitError(
                "A history graph record exceeds its size limit.".into(),
            ));
        }
        buffer.extend_from_slice(&bytes[..count]);
        reader.consume(count + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(true);
        }
    }
}

fn cancelled() -> Result<()> {
    if Cancellation::current().is_some_and(|token| token.is_cancelled()) {
        Err(GitError("The Git read was cancelled.".into()))
    } else {
        Ok(())
    }
}
fn invalid() -> GitError {
    GitError("Invalid metadata in the history graph.".into())
}

struct Temporary {
    file: Option<File>,
    path: PathBuf,
}
impl Temporary {
    fn new() -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rustgit-sort-{}-{time}-{}.cache",
            std::process::id(),
            NEXT.fetch_add(1, AtomicOrdering::Relaxed)
        ));
        let file = crate::temporary::create(&path)?;
        Ok(Self {
            file: Some(file),
            path,
        })
    }
    fn file(&mut self) -> Result<&mut File> {
        self.file.as_mut().ok_or_else(invalid)
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::fs::OpenOptions;
    #[test]
    fn mapped_arrays_keep_alignment_and_release_the_private_file() {
        let values = [1_u32, 3, 9];
        let arrays = Arrays::new(&[&[7], bytemuck::cast_slice(&values), &[]]).unwrap();
        let path = arrays._file.path.clone();
        assert_eq!(arrays.at::<u8>(0).unwrap(), [7]);
        assert_eq!(arrays.at::<u32>(1).unwrap(), values);
        assert!(arrays.at::<u64>(0).is_err());
        assert!(arrays.at::<u32>(2).unwrap().is_empty());
        #[cfg(windows)]
        assert!(OpenOptions::new().write(true).open(&path).is_err());
        drop(arrays);
        assert!(!path.exists());
        let empty = Arrays::new(&[]).unwrap();
        assert!(empty.at::<u32>(0).is_err());
    }
    #[test]
    fn temporary_files_close_before_removal() {
        let file = Temporary::new().unwrap();
        let path = file.path.clone();
        assert!(file.file.as_ref().unwrap().metadata().is_ok());
        drop(file);
        assert!(!path.exists());
    }
    #[test]
    fn os_removes_files_when_the_child_process_skips_rust_destructors() {
        const CHILD: &str = "RUSTGIT_CACHE_CLEANUP_CHILD";
        if let Some(marker) = std::env::var_os(CHILD) {
            let arrays = Arrays::new(&[bytemuck::cast_slice(&[1_u32, 2, 3])]).unwrap();
            let temporary = Temporary::new().unwrap();
            std::fs::write(
                marker,
                format!(
                    "{}\n{}\n",
                    arrays._file.path.display(),
                    temporary.path.display()
                ),
            )
            .unwrap();
            std::mem::forget(arrays);
            std::mem::forget(temporary);
            std::process::exit(0);
        }
        let marker = Temporary::new().unwrap().path.with_extension("marker");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "log_order::tests::os_removes_files_when_the_child_process_skips_rust_destructors",
                "--nocapture",
            ])
            .env(CHILD, &marker)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths = std::fs::read_to_string(&marker).unwrap();
        std::fs::remove_file(marker).unwrap();
        assert_eq!(paths.lines().count(), 2);
        for path in paths.lines() {
            assert!(
                !Path::new(path).exists(),
                "The temporary file remains: {path}"
            );
        }
    }
    #[test]
    fn metadata_lines_have_a_size_limit() {
        let mut bytes = Vec::new();
        assert!(line(&mut BufReader::new(&b"record\nnext"[..]), &mut bytes).unwrap());
        assert_eq!(bytes, b"record");
        assert!(
            line(
                &mut BufReader::new(&vec![b'a'; 4 * 1024 * 1024 + 1][..]),
                &mut bytes
            )
            .is_err()
        );
        assert!(decode(b"invalid").is_err());
    }
}
