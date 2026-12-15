use crate::{
    cancellation::Cancellation,
    editor_file::hash,
    git::{DIFF_LIMIT, GitError, Repository},
    text_search::Matcher,
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::sync_channel,
    },
    thread,
    time::{Duration, Instant},
};

const MAX_PATH_BYTES: usize = 16 * 1024 * 1024;
const MAX_MATCHES: usize = 2000;
const FILES_PER_CHUNK: usize = 16;
const MAX_READERS: usize = 4;

pub type OpenDocuments = HashMap<PathBuf, Arc<String>>;

#[derive(Default)]
pub struct Filter {
    pub directory: Option<PathBuf>,
    pub paths: Option<HashSet<PathBuf>>,
    pub mask: Option<regex::Regex>,
}

impl Filter {
    pub fn file_mask(mask: &str) -> Result<Option<regex::Regex>, &'static str> {
        if mask.trim().is_empty() {
            return Ok(None);
        }
        if mask.len() > 4096 {
            return Err("File mask is too long");
        }
        let alternatives = mask
            .split([',', ';'])
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
            .map(|pattern| {
                regex::escape(pattern)
                    .replace(r"\*", ".*")
                    .replace(r"\?", ".")
            })
            .collect::<Vec<_>>();
        let pattern = format!(r"\A(?:{})\z", alternatives.join("|"));
        regex::RegexBuilder::new(&pattern)
            .case_insensitive(cfg!(windows))
            .build()
            .map(Some)
            .map_err(|_| "Invalid file mask")
    }

    fn includes(&self, path: &Path) -> bool {
        self.directory
            .as_ref()
            .is_none_or(|root| path.starts_with(root))
            && self.mask.as_ref().is_none_or(|mask| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| mask.is_match(name))
            })
    }
}

#[derive(Clone)]
pub struct Hit {
    pub range: Range<usize>,
    pub line: usize,
    pub column: usize,
    pub snippet: String,
    pub snippet_match: Range<usize>,
}

pub struct FileMatches {
    pub path: PathBuf,
    pub fingerprint: [u8; 32],
    pub hits: Vec<Hit>,
}

#[derive(Default)]
pub struct Results {
    pub files: Vec<FileMatches>,
    pub truncated: bool,
}

pub struct Edit {
    pub path: PathBuf,
    pub fingerprint: [u8; 32],
    pub ranges: Vec<Range<usize>>,
    pub matcher: Matcher,
}

impl Edit {
    pub fn apply(&self, source: &str, replacement: &str) -> Result<String, GitError> {
        if hash(source) != self.fingerprint {
            return Err(GitError(
                "The file changed after the search. Search again.".into(),
            ));
        }
        self.matcher
            .replace_ranges(source, self.ranges.iter().cloned(), replacement, DIFF_LIMIT)
            .ok_or_else(|| {
                GitError("The replacement is invalid or exceeds the editor limit.".into())
            })
    }
}

impl Repository {
    pub fn search_project(
        &self,
        matcher: &Matcher,
        open: &OpenDocuments,
        filter: &Filter,
        mut emit: impl FnMut(Vec<FileMatches>) -> bool,
    ) -> Result<bool, GitError> {
        let output = self.run(
            [
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "--deduplicate",
                "-z",
            ],
            None,
            MAX_PATH_BYTES,
        )?;
        let wanted = filter.paths.as_ref().map(|paths| {
            paths
                .iter()
                .map(|path| path_key(path))
                .collect::<HashSet<_>>()
        });
        let mut paths: Vec<_> = output
            .stdout
            .split_inclusive(|byte| *byte == 0)
            .filter_map(|entry| std::str::from_utf8(entry.strip_suffix(&[0])?).ok())
            .map(Path::new)
            .filter(|path| {
                filter.includes(path)
                    && wanted
                        .as_ref()
                        .is_none_or(|wanted| wanted.contains(&path_key(path)))
            })
            .collect();
        paths.sort_unstable();
        paths.dedup();
        if paths.is_empty() {
            return Ok(output.truncated);
        }
        let opened: HashMap<_, _> = open
            .iter()
            .map(|(path, text)| (path_key(path), text.as_str()))
            .collect();
        let chunks = paths.len().div_ceil(FILES_PER_CHUNK);
        let workers = thread::available_parallelism()
            .map_or(1, |count| count.get())
            .min(MAX_READERS)
            .min(chunks);
        let stop = AtomicBool::new(false);
        let cancel = Cancellation::current();

        thread::scope(|scope| {
            let mut lanes = Vec::with_capacity(workers);
            for lane in 0..workers {
                let (send, receive) = sync_channel(0);
                lanes.push(receive);
                let paths = &paths;
                let opened = &opened;
                let matcher = matcher.clone();
                let stop = &stop;
                let cancel = cancel.as_ref();
                scope.spawn(move || {
                    let mut bytes = Vec::new();
                    let mut normalized = String::new();
                    for chunk in paths.chunks(FILES_PER_CHUNK).skip(lane).step_by(workers) {
                        let mut files = Vec::new();
                        // One extra match distinguishes an exact limit from truncated results.
                        let mut remaining = MAX_MATCHES + 1;
                        for path in chunk {
                            if stop.load(Ordering::Relaxed)
                                || cancel.is_some_and(Cancellation::is_cancelled)
                            {
                                return;
                            }
                            let draft = (!opened.is_empty())
                                .then(|| opened.get(&path_key(path)))
                                .flatten();
                            let text = if let Some(&draft) = draft {
                                draft
                            } else {
                                let Some(text) = self.search_file_text(path, &mut bytes) else {
                                    continue;
                                };
                                if matcher.is_raw_miss(text) {
                                    continue;
                                }
                                normalize_newlines(text, &mut normalized)
                            };
                            let hits = find_hits(&matcher, text, remaining);
                            if !hits.is_empty() {
                                remaining -= hits.len();
                                files.push(FileMatches {
                                    path: path.to_path_buf(),
                                    fingerprint: hash(text),
                                    hits,
                                });
                                if remaining == 0 {
                                    break;
                                }
                            }
                        }
                        if send.send(files).is_err() {
                            return;
                        }
                    }
                });
            }

            let mut batch = Vec::new();
            let mut first_batch = true;
            let mut last_emit = Instant::now();
            let mut remaining = MAX_MATCHES;
            let mut truncated = output.truncated;
            for chunk in 0..chunks {
                // Read each lane in file order so selection and the result cap are deterministic.
                let Ok(files) = lanes[chunk % workers].recv() else {
                    return Err(GitError("Search cancelled.".into()));
                };
                if cancel.as_ref().is_some_and(Cancellation::is_cancelled) {
                    return Err(GitError("Search cancelled.".into()));
                }
                let mut exceeded = false;
                for mut file in files {
                    exceeded = file.hits.len() > remaining;
                    file.hits.truncate(remaining);
                    remaining -= file.hits.len();
                    if !file.hits.is_empty() {
                        batch.push(file);
                    }
                    if exceeded {
                        break;
                    }
                }
                if !batch.is_empty()
                    && (first_batch
                        || batch.len() >= 32
                        || last_emit.elapsed() >= Duration::from_millis(35))
                {
                    if !emit(std::mem::take(&mut batch)) {
                        stop.store(true, Ordering::Relaxed);
                        return Err(GitError("Search cancelled.".into()));
                    }
                    first_batch = false;
                    last_emit = Instant::now();
                }
                if exceeded {
                    truncated = true;
                    stop.store(true, Ordering::Relaxed);
                    break;
                }
            }
            if !batch.is_empty() && !emit(batch) {
                return Err(GitError("Search cancelled.".into()));
            }
            Ok(truncated)
        })
    }

    pub fn replace_project_matches(&self, edit: &Edit, replacement: &str) -> Result<(), GitError> {
        let loaded = self.editor_file(&edit.path)?;
        let text = edit.apply(&loaded.text, replacement)?;
        if text != loaded.text {
            self.save_editor_file(&loaded.version, &text)?;
        }
        Ok(())
    }
}

fn path_key(path: &Path) -> Cow<'_, Path> {
    #[cfg(windows)]
    if let Some(text) = path.to_str()
        && text
            .bytes()
            .any(|byte| byte == b'\\' || byte.is_ascii_uppercase())
    {
        return Cow::Owned(PathBuf::from(text.replace('\\', "/").to_ascii_lowercase()));
    }
    Cow::Borrowed(path)
}

fn normalize_newlines<'a>(text: &'a str, buffer: &'a mut String) -> &'a str {
    let mut breaks = text.match_indices("\r\n").peekable();
    if breaks.peek().is_none() {
        return text;
    }
    buffer.clear();
    let mut offset = 0;
    for (index, _) in breaks {
        buffer.push_str(&text[offset..index]);
        buffer.push('\n');
        offset = index + 2;
    }
    buffer.push_str(&text[offset..]);
    buffer
}

fn find_hits(matcher: &Matcher, text: &str, limit: usize) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut line_start = 0;
    let mut line = 1;
    let mut scanned = 0;
    let mut column = 1;
    for range in matcher.ranges(text).take(limit) {
        let between = &text[scanned..range.start];
        if let Some(last_newline) = between.rfind('\n') {
            line += between.bytes().filter(|&byte| byte == b'\n').count();
            line_start = scanned + last_newline + 1;
            column = text[line_start..range.start].chars().count() + 1;
        } else {
            column += between.chars().count();
        }
        scanned = range.start;
        let left = text[line_start..range.start]
            .char_indices()
            .rev()
            .nth(64)
            .map_or(line_start, |(at, _)| line_start + at);
        let snippet: String = text[left..]
            .chars()
            .take(180)
            .take_while(|&character| character != '\n')
            .collect();
        let snippet_match =
            (range.start - left).min(snippet.len())..(range.end - left).min(snippet.len());
        hits.push(Hit {
            column,
            range,
            line,
            snippet,
            snippet_match,
        });
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_rejects_a_changed_search_snapshot() {
        let edit = Edit {
            path: PathBuf::from("file.txt"),
            fingerprint: hash("needle one"),
            ranges: std::iter::once(0..6).collect(),
            matcher: crate::text_search::Options::default()
                .compile("needle")
                .unwrap()
                .unwrap(),
        };
        assert_eq!(edit.apply("needle one", "new").unwrap(), "new one");
        assert!(edit.apply("needle two", "new").is_err());
    }

    #[test]
    fn file_masks_combine_with_directory_scope() {
        let filter = Filter {
            directory: Some(PathBuf::from("src")),
            mask: Filter::file_mask("*.rs; readm?.md").unwrap(),
            ..Filter::default()
        };
        assert!(filter.includes(Path::new("src/core/lib.rs")));
        assert!(filter.includes(Path::new("src/readme.md")));
        assert!(!filter.includes(Path::new("src/text.txt")));
        assert!(!filter.includes(Path::new("docs/readme.md")));
    }
}
