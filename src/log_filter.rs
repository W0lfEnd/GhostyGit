use crate::git::{Commit, GitError, LOG_PAGE_SIZE, Repository, parse_log, valid_oid};
use regex::Regex;
use std::{
    collections::BTreeSet,
    ffi::OsString,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

const LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphOptions {
    #[default]
    Date,
    Bek,
    FirstParent,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub text: String,
    pub regex: bool,
    pub match_case: bool,
    pub branches: Vec<String>,
    pub users: Vec<String>,
    pub after: Option<i64>,
    pub before: Option<i64>,
    pub paths: Vec<PathBuf>,
    pub graph: GraphOptions,
    pub no_merges: bool,
    pub unpushed_only: bool,
}

pub struct Prepared {
    pub filters: Filters,
    revisions: Vec<String>,
    hashes: bool,
    authors: Vec<String>,
    paths: Vec<PathBuf>,
    sort_plan: Option<crate::log_order::Plan>,
    order: Mutex<Option<crate::log_order::Order>>,
}

pub(crate) struct HistoryPage {
    pub(crate) commits: Vec<Commit>,
    pub(crate) parents: Option<Vec<Vec<crate::graph::Parent>>>,
    pub(crate) more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Author {
    pub name: String,
    pub email: String,
}

impl Author {
    pub fn presentation(&self) -> String {
        let name = if self.name.is_empty() {
            self.email.split('@').next().unwrap_or(&self.email)
        } else {
            &self.name
        };
        if let Some((first, last)) = name_parts(name) {
            [first, last]
                .into_iter()
                .map(|part| {
                    let mut chars = part.chars();
                    chars.next().map_or_else(String::new, |first| {
                        first.to_uppercase().chain(chars).collect::<String>()
                    })
                })
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            name.to_owned()
        }
    }
    fn exact(&self) -> String {
        if self.name.is_empty() {
            self.email.clone()
        } else if self.email.is_empty() {
            self.name.clone()
        } else {
            format!("{} <{}>", self.name, self.email)
        }
    }
    fn matches_name(&self, value: &str) -> bool {
        let value = standard_name(value);
        standard_name(&self.name) == value
            || self
                .email
                .split_once('@')
                .is_some_and(|(name, _)| standard_name(&name.to_lowercase()) == value)
    }
}

#[derive(Clone, Debug)]
pub struct Users {
    root: PathBuf,
    revisions: Vec<String>,
    pub authors: Arc<Vec<Author>>,
    pub current: Option<Author>,
}

fn standard_name(value: &str) -> String {
    // Rebased only folds case for printable ASCII names.
    if value.bytes().all(|byte| (32..=126).contains(&byte)) {
        if let Some((first, last)) = name_parts(value) {
            return format!(
                "{} {}",
                first.to_ascii_lowercase(),
                last.to_ascii_lowercase()
            );
        }
        value.to_ascii_lowercase()
    } else {
        value.to_owned()
    }
}

fn name_parts(value: &str) -> Option<(&str, &str)> {
    static PATTERN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?-u)^([A-Za-z0-9_]+)[[:punct:][:space:]]([A-Za-z0-9_]+)$")
            .expect("the reference name pattern")
    });
    let captures = PATTERN.captures(value)?;
    Some((captures.get(1)?.as_str(), captures.get(2)?.as_str()))
}

impl Filters {
    pub fn validate(&self) -> Result<(), GitError> {
        if self.text.len() > 256 * 1024
            || self.text.contains('\0')
            || self.branches.len() > 1024
            || self.branches.iter().any(|value| {
                value.is_empty() || value.contains(['\0', '\r', '\n']) || value.len() > 4096
            })
            || self.branches.iter().map(String::len).sum::<usize>() > 256 * 1024
            || self.users.len() > 1024
            || self.users.iter().any(|value| {
                value.is_empty() || value.contains(['\0', '\r', '\n']) || value.len() > 4096
            })
            || self.users.iter().map(String::len).sum::<usize>() > 256 * 1024
            || self.paths.len() > 1024
            || self.paths.iter().any(|path| {
                path.as_os_str().is_empty()
                    || path
                        .to_str()
                        .is_none_or(|path| path.contains('\0') || path.len() > 32 * 1024)
            })
            || self
                .paths
                .iter()
                .map(|path| path.as_os_str().len())
                .sum::<usize>()
                > 256 * 1024
            || self
                .after
                .into_iter()
                .chain(self.before)
                .any(|value| !(0..=253402300799).contains(&value))
            || self
                .after
                .zip(self.before)
                .is_some_and(|(after, before)| after > before)
        {
            return Err(GitError(
                "The log filters exceed their size limit or contain invalid text.".into(),
            ));
        }
        Ok(())
    }
}

impl Repository {
    pub fn log_path_directory(
        &self,
        relative: &Path,
        offset: usize,
    ) -> Result<crate::navigation::Directory, GitError> {
        use crate::navigation::{DIRECTORY_PAGE, Directory, DirectoryEntry};
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(GitError("Select a folder inside the repository.".into()));
        }
        let mut parent = self.root.clone();
        for component in relative.components() {
            parent.push(component);
            let metadata = std::fs::symlink_metadata(&parent)?;
            if !metadata.is_dir() || is_link(&metadata) {
                return Err(GitError(
                    "The path chooser does not follow linked folders.".into(),
                ));
            }
        }
        let mut args: Vec<OsString> = ["ls-files", "--cached", "-z", "--"]
            .into_iter()
            .map(Into::into)
            .collect();
        args.push(if relative.as_os_str().is_empty() {
            ".".into()
        } else {
            relative.as_os_str().to_owned()
        });
        let output = self.run(args, None, LIMIT)?;
        if output.truncated {
            return Err(GitError(
                "The tracked paths exceed the chooser size limit.".into(),
            ));
        }
        let mut names = BTreeSet::new();
        for bytes in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|bytes| !bytes.is_empty())
        {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| GitError("A tracked path is not UTF-8.".into()))?;
            let path = Path::new(text);
            let tail = path
                .strip_prefix(relative)
                .map_err(|_| GitError("Git returned a path outside the selected folder.".into()))?;
            if let Some(Component::Normal(name)) = tail.components().next() {
                names.insert(relative.join(name));
            }
        }
        let mut entries = Vec::new();
        for path in names {
            let metadata = match std::fs::symlink_metadata(self.root.join(&path)) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            let symlink = is_link(&metadata);
            entries.push(DirectoryEntry {
                path,
                directory: metadata.is_dir() && !symlink,
                symlink,
                expandable: metadata.is_dir() && !symlink,
            });
        }
        entries.sort_by_cached_key(|entry| {
            (
                !entry.directory,
                entry.path.to_string_lossy().to_lowercase(),
            )
        });
        let more = entries.len() > offset.saturating_add(DIRECTORY_PAGE);
        Ok(Directory {
            path: relative.to_owned(),
            offset,
            entries: entries
                .into_iter()
                .skip(offset)
                .take(DIRECTORY_PAGE)
                .collect(),
            more,
        })
    }
    pub fn prepare_log(&self, filters: Filters) -> Result<Prepared, GitError> {
        self.prepare_log_cached(filters, &mut None, &crate::log_order::Cache::default())
    }

    pub fn log_users(&self, cached: Option<&Arc<Users>>) -> Result<Arc<Users>, GitError> {
        let revisions = self.history_revisions()?;
        let current = self.log_current_user()?;
        if let Some(cached) =
            cached.filter(|cached| cached.root == self.root && cached.revisions == revisions)
        {
            if cached.current == current {
                return Ok(cached.clone());
            }
            return Ok(Arc::new(Users {
                root: self.root.clone(),
                revisions,
                authors: cached.authors.clone(),
                current,
            }));
        }
        let mut authors = BTreeSet::new();
        if !revisions.is_empty() {
            let output = self.run(
                [
                    "shortlog",
                    "-s",
                    "--group=format:%an <%ae>",
                    "--exclude=refs/rustgit/shelves/*",
                    "--all",
                    "HEAD",
                ],
                None,
                LIMIT,
            )?;
            if output.truncated {
                return Err(GitError("The author list exceeds its size limit.".into()));
            }
            let text = std::str::from_utf8(&output.stdout)
                .map_err(|_| GitError("The author list is not UTF-8.".into()))?;
            for line in text.lines() {
                let (_, author) = line
                    .split_once('\t')
                    .ok_or_else(|| GitError("Git returned an invalid author record.".into()))?;
                let (name, email) = author
                    .strip_suffix('>')
                    .and_then(|value| value.rsplit_once(" <"))
                    .ok_or_else(|| GitError("Git returned an invalid author record.".into()))?;
                authors.insert(Author {
                    name: name.into(),
                    email: email.into(),
                });
            }
            if self.history_revisions()? != revisions {
                return Err(GitError(
                    "The repository changed. Open the User filter again.".into(),
                ));
            }
        }
        Ok(Arc::new(Users {
            root: self.root.clone(),
            revisions,
            authors: Arc::new(authors.into_iter().collect()),
            current,
        }))
    }

    fn log_current_user(&self) -> Result<Option<Author>, GitError> {
        let read = |key: &str| -> Result<String, GitError> {
            let Some(output) = self.run_optional(["config", "--get", key], 16 * 1024)? else {
                return Ok(String::new());
            };
            if output.truncated {
                return Err(GitError("The Git identity exceeds its size limit.".into()));
            }
            Ok(String::from_utf8_lossy(&output.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_owned())
        };
        let name = read("user.name")?;
        if name.is_empty() {
            return Ok(None);
        }
        Ok(Some(Author {
            name,
            email: read("user.email")?,
        }))
    }

    pub(crate) fn prepare_log_cached(
        &self,
        filters: Filters,
        cached: &mut Option<Arc<Users>>,
        graph_cache: &crate::log_order::Cache,
    ) -> Result<Prepared, GitError> {
        filters.validate()?;
        // Rebased gives matching hashes priority over all other filters.
        let words: Vec<_> = filters
            .text
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .filter(|word| !word.is_empty())
            .collect();
        if !words.is_empty()
            && words.iter().all(|word| {
                (7..=64).contains(&word.len()) && word.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        {
            if words.len() > 128 {
                return Err(GitError("Select at most 128 commit hashes.".into()));
            }
            let mut candidates = BTreeSet::new();
            for word in words {
                let output = self.run(
                    ["rev-parse", &format!("--disambiguate={word}")],
                    None,
                    LIMIT,
                )?;
                if output.truncated {
                    return Err(GitError("The hash matches exceed their size limit.".into()));
                }
                for id in String::from_utf8_lossy(&output.stdout).lines() {
                    valid_oid(id)?;
                    candidates.insert(id.to_owned());
                    if candidates.len() > 8192 {
                        return Err(GitError("Use longer hashes to reduce the matches.".into()));
                    }
                }
            }
            if !candidates.is_empty() {
                let input = candidates.into_iter().collect::<Vec<_>>().join("\n") + "\n";
                let output = self.run(
                    ["cat-file", "--batch-check=%(objectname) %(objecttype)"],
                    Some(input.as_bytes()),
                    LIMIT,
                )?;
                if output.truncated {
                    return Err(GitError("The hash matches exceed their size limit.".into()));
                }
                let mut revisions: Vec<_> = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .filter_map(|line| line.strip_suffix(" commit").map(str::to_owned))
                    .collect();
                if !revisions.is_empty() {
                    if filters.unpushed_only {
                        let mut local = Vec::new();
                        for id in revisions {
                            let contains = |reference| {
                                self.run(
                                    [
                                        "for-each-ref",
                                        "--count=1",
                                        "--format=%(objectname)",
                                        "--contains",
                                        &id,
                                        reference,
                                    ],
                                    None,
                                    256,
                                )
                                .map(|output| !output.stdout.is_empty())
                            };
                            if contains("refs/heads/")? && !contains("refs/remotes/")? {
                                local.push(id);
                            }
                        }
                        revisions = local;
                    }
                    return Ok(Prepared {
                        filters,
                        revisions,
                        hashes: true,
                        authors: Vec::new(),
                        paths: Vec::new(),
                        sort_plan: Some(
                            crate::log_order::Plan::new(self, self.history_revisions()?)?
                                .with_cache(graph_cache),
                        ),
                        order: Mutex::new(None),
                    });
                }
            }
        }
        let mut revisions = if filters.branches.is_empty() {
            if filters.unpushed_only {
                Vec::new()
            } else {
                self.history_revisions()?
            }
        } else {
            let mut branches: Vec<_> = self
                .branches()?
                .into_iter()
                .map(|branch| (branch.name, branch.id))
                .collect();
            if let Some(output) =
                self.run_optional(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"], 4096)?
            {
                let head = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                valid_oid(&head)?;
                branches.push(("HEAD".into(), head));
            }
            let has_includes = filters.branches.iter().any(|value| !value.starts_with('-'));
            let mut included = vec![!has_includes; branches.len()];
            let mut excluded = vec![false; branches.len()];
            // Compile one expression at a time to bound temporary memory.
            for value in &filters.branches {
                let (exclude, pattern) = value
                    .strip_prefix('-')
                    .map_or((false, value.as_str()), |value| (true, value));
                let regex = if branches.iter().any(|(name, _)| name == pattern) {
                    None
                } else {
                    Regex::new(&format!("^(?:{pattern})$")).ok()
                };
                for (index, (name, _)) in branches.iter().enumerate() {
                    if pattern == name || regex.as_ref().is_some_and(|regex| regex.is_match(name)) {
                        if exclude {
                            excluded[index] = true;
                        } else {
                            included[index] = true;
                        }
                    }
                }
            }
            let mut tips: Vec<_> = branches
                .into_iter()
                .enumerate()
                .filter_map(|(index, (_, id))| (included[index] && !excluded[index]).then_some(id))
                .collect();
            tips.sort_unstable();
            tips.dedup();
            tips
        };
        if filters.unpushed_only {
            let references = self.branches()?;
            if filters.branches.is_empty() {
                revisions.extend(
                    references
                        .iter()
                        .filter(|reference| reference.local)
                        .map(|reference| reference.id.clone()),
                );
            }
            if !revisions.is_empty() {
                revisions.extend(
                    references
                        .into_iter()
                        .filter(|reference| !reference.local)
                        .map(|reference| format!("^{}", reference.id)),
                );
                revisions.sort_unstable();
                revisions.dedup();
            }
        }
        let mut authors = BTreeSet::new();
        if !filters.users.is_empty() {
            let users = self.log_users(cached.as_ref())?;
            for value in &filters.users {
                if value == "*" {
                    if let Some(current) = &users.current {
                        let same_names: Vec<_> = users
                            .authors
                            .iter()
                            .filter(|author| author.matches_name(&current.name))
                            .collect();
                        let emails: BTreeSet<_> = same_names
                            .iter()
                            .map(|author| author.email.to_lowercase())
                            .collect();
                        for author in users.authors.iter().filter(|author| {
                            same_names.contains(author)
                                || current.email.split_once('@').is_some_and(|(name, _)| {
                                    author.matches_name(name)
                                        && emails.contains(&author.email.to_lowercase())
                                })
                        }) {
                            authors.insert(author.exact());
                        }
                    }
                } else {
                    for author in users
                        .authors
                        .iter()
                        .filter(|author| author.matches_name(value))
                    {
                        authors.insert(author.exact());
                    }
                }
            }
            *cached = Some(users);
        }
        let paths = filters
            .paths
            .iter()
            .map(|path| self.log_relative_path(path))
            .collect::<Result<Vec<_>, _>>()?;
        let sort_plan = if filters.graph != GraphOptions::Date
            || filters.no_merges
            || !filters.text.trim().is_empty()
            || !filters.branches.is_empty()
            || !filters.users.is_empty()
            || filters.after.is_some()
            || filters.before.is_some()
            || !filters.paths.is_empty()
        {
            let revisions = if filters.branches.is_empty() && !filters.unpushed_only {
                revisions.clone()
            } else {
                self.history_revisions()?
            };
            Some(crate::log_order::Plan::new(self, revisions)?.with_cache(graph_cache))
        } else {
            graph_cache.clear();
            None
        };
        Ok(Prepared {
            filters,
            revisions,
            hashes: false,
            authors: authors.into_iter().collect(),
            paths,
            sort_plan,
            order: Mutex::new(None),
        })
    }

    pub fn log_relative_path(&self, path: &Path) -> Result<PathBuf, GitError> {
        let mut absolute = if path.is_absolute() {
            PathBuf::new()
        } else {
            self.root.clone()
        };
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    absolute.pop();
                }
                _ => absolute.push(part.as_os_str()),
            }
        }
        // Compare components so Windows extended prefixes and case do not change the result.
        let text = |path: &Path| {
            if cfg!(windows) {
                path.to_string_lossy().replace('\\', "/")
            } else {
                path.to_string_lossy().into_owned()
            }
        };
        let root_text = text(&self.root);
        let path_text = text(&absolute);
        let root_parts: Vec<_> = root_text
            .trim_start_matches("//?/")
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let path_parts: Vec<_> = path_text
            .trim_start_matches("//?/")
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        if path_parts.len() < root_parts.len()
            || !root_parts.iter().zip(&path_parts).all(|(a, b)| {
                if cfg!(windows) {
                    a.eq_ignore_ascii_case(b)
                } else {
                    a == b
                }
            })
        {
            return Err(GitError("Select paths inside the repository.".into()));
        }
        let result: PathBuf = path_parts[root_parts.len()..].iter().collect();
        Ok(if result.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            result
        })
    }
}

pub(crate) fn read_commit_details(repo: &Repository, input: &str) -> Result<Vec<Commit>, GitError> {
    let output = repo.run(
        [
            "-c",
            "log.mailmap=false",
            "log",
            "--stdin",
            "--no-walk=unsorted",
            "--decorate=full",
            "--date=format-local:%d/%m/%y, %H:%M",
            "--format=%H%x00%P%x00%an%x00%ae%x00%ad%x00%s%x00%D%x00",
        ],
        Some(input.as_bytes()),
        LIMIT,
    )?;
    if output.truncated {
        return Err(GitError(
            "The history page exceeds its memory limit.".into(),
        ));
    }
    parse_log(&output.stdout)
}

impl Prepared {
    pub fn revisions(&self) -> &[String] {
        &self.revisions
    }

    pub fn page(&self, repo: &Repository, offset: usize) -> Result<(Vec<Commit>, bool), GitError> {
        let page = self.history_page(repo, offset)?;
        Ok((page.commits, page.more))
    }

    pub(crate) fn history_page(
        &self,
        repo: &Repository,
        offset: usize,
    ) -> Result<HistoryPage, GitError> {
        if self.revisions.is_empty()
            || !self.hashes
                && (!self.filters.users.is_empty() && self.authors.is_empty()
                    || self.filters.before == Some(0))
        {
            return Ok(HistoryPage {
                commits: Vec::new(),
                parents: None,
                more: false,
            });
        }
        let input = self.revisions.join("\n") + "\n";
        let mut stored = self
            .order
            .lock()
            .map_err(|_| GitError("The history sort lock failed.".into()))?;
        if stored.is_none()
            && let Some(plan) = &self.sort_plan
        {
            *stored = Some(crate::log_order::Order::build(
                repo,
                plan,
                &self.arguments(None, true),
                input.as_bytes(),
                self.filters.graph,
                (!self.hashes && !self.filters.unpushed_only && !self.filters.branches.is_empty())
                    .then_some(self.revisions.as_slice()),
            )?);
        }
        if let Some(order) = stored.as_mut() {
            let page = order.page(offset, LOG_PAGE_SIZE)?;
            if page.input.is_empty() {
                return Ok(HistoryPage {
                    commits: Vec::new(),
                    parents: Some(Vec::new()),
                    more: false,
                });
            }
            let commits = read_commit_details(repo, &page.input)?;
            if commits.len() != page.parents.len()
                || commits
                    .iter()
                    .map(|commit| commit.id.as_str())
                    .ne(page.input.lines())
            {
                return Err(GitError(
                    "The history page changed. Refresh the log.".into(),
                ));
            }
            return Ok(HistoryPage {
                commits,
                parents: Some(page.parents),
                more: page.more,
            });
        }
        let output = repo.run(
            self.arguments(Some(offset), false),
            Some(input.as_bytes()),
            LIMIT,
        )?;
        if output.truncated {
            return Err(GitError(
                "The history page exceeds its memory limit.".into(),
            ));
        }
        let mut commits = parse_log(&output.stdout)?;
        let more = commits.len() > LOG_PAGE_SIZE;
        commits.truncate(LOG_PAGE_SIZE);
        Ok(HistoryPage {
            commits,
            parents: None,
            more,
        })
    }

    pub(crate) fn has_order(&self) -> Result<bool, GitError> {
        self.order
            .lock()
            .map(|order| order.is_some())
            .map_err(|_| GitError("The history sort lock failed.".into()))
    }

    pub(crate) fn row_of(&self, repo: &Repository, id: &str) -> Result<Option<usize>, GitError> {
        let mut order = self
            .order
            .lock()
            .map_err(|_| GitError("The history sort lock failed.".into()))?;
        if let Some(order) = order.as_mut() {
            return order.row_of(id);
        }
        // A nonempty filtered log has built its order while reading page one.
        // For an unfiltered log, build the disk order once for all subsequent pages.
        let input = self.revisions.join("\n") + "\n";
        let mut linear = crate::log_order::Order::linear(repo, input.as_bytes())?;
        let row = linear.row_of(id)?;
        *order = Some(linear);
        Ok(row)
    }

    pub(crate) fn relatives(
        &self,
        repo: &Repository,
        row: usize,
        id: &str,
        parent: bool,
    ) -> Result<Vec<crate::history::Relative>, GitError> {
        let mut order = self
            .order
            .lock()
            .map_err(|_| GitError("The history sort lock failed.".into()))?;
        if order.is_none() {
            let input = self.revisions.join("\n") + "\n";
            *order = Some(crate::log_order::Order::linear(repo, input.as_bytes())?);
        }
        order
            .as_mut()
            .expect("history order")
            .relatives(row, id, parent)
    }

    fn arguments(&self, offset: Option<usize>, ids_only: bool) -> Vec<OsString> {
        let mut args = vec![
            "-c".to_owned(),
            "log.mailmap=false".into(),
            "log".into(),
            "--stdin".into(),
            "--date-order".into(),
            "--decorate=full".into(),
            "--date=format-local:%d/%m/%y, %H:%M".into(),
            if ids_only {
                "--format=%H"
            } else {
                "--format=%H%x00%P%x00%an%x00%ae%x00%ad%x00%s%x00%D%x00"
            }
            .into(),
        ];
        if let Some(offset) = offset {
            args.extend([
                format!("--skip={offset}"),
                format!("--max-count={}", LOG_PAGE_SIZE + 1),
            ]);
        }
        if self.hashes {
            args.push("--no-walk=sorted".into());
        } else {
            // GitLogProvider also uses this for first-parent path matching.
            if self.filters.graph == GraphOptions::FirstParent {
                args.push("--first-parent".into());
            }
            if self.filters.no_merges {
                args.push("--no-merges".into());
            }
            // Invalid expressions fall back to literal text in the reference.
            let has_text = !self.filters.text.trim().is_empty();
            let regex = !has_text || self.filters.regex && Regex::new(&self.filters.text).is_ok();
            args.push(
                if regex {
                    "--extended-regexp"
                } else {
                    "--fixed-strings"
                }
                .into(),
            );
            if !has_text || !self.filters.match_case {
                args.push("--regexp-ignore-case".into());
            }
            if has_text {
                args.push(format!("--grep={}", self.filters.text));
            }
            for author in &self.authors {
                let pattern = if regex {
                    format!("^{}$", escape_ere(author))
                } else {
                    author.clone()
                };
                args.push(format!("--author={pattern}"));
            }
            if let Some(after) = self.filters.after {
                args.push(format!("--since-as-filter=@{}", after + 1));
            }
            if let Some(before) = self.filters.before {
                args.push(format!("--before=@{}", before - 1));
            }
            if !self.paths.is_empty() {
                args.extend(["--full-history".into(), "--simplify-merges".into()]);
            }
        }
        let mut args: Vec<OsString> = args.into_iter().map(OsString::from).collect();
        if !self.hashes && !self.paths.is_empty() {
            args.push("--".into());
            args.extend(self.paths.iter().map(|path| path.as_os_str().to_owned()));
        }
        args
    }
}

fn escape_ere(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if "\\.^$|?*+()[]{}".contains(ch) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}
