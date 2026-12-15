use crate::git::{
    Change, Commit, GitError, LOG_PAGE_SIZE, Repository, parse_log, path_from_bytes, valid_oid,
};
use std::{collections::BTreeMap, path::PathBuf};

const REFS_LIMIT: usize = 4 * 1024 * 1024;
const FILES_LIMIT: usize = 16 * 1024 * 1024;
const NEW_BRANCH_LIMIT: usize = 1000;
type Result<T> = std::result::Result<T, GitError>;

#[path = "push_recovery.rs"]
mod recovery;
pub use recovery::{
    Attempt, RebaseConfirmation, RebaseWarning, Recovery, Rejected, UpdateMethod, UpdateResult,
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Target {
    pub remote: String,
    pub branch: String,
}

impl Target {
    pub fn reference(&self) -> String {
        if self.branch.starts_with("refs/") {
            self.branch.clone()
        } else {
            format!("refs/heads/{}", self.branch)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tags {
    #[default]
    None,
    All,
    Follow,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub tags: Tags,
    pub force: bool,
    pub skip_hooks: bool,
    pub set_upstream: bool,
}

/// The selected commit and the local branch used to suggest a destination.
#[derive(Clone, Debug)]
pub struct RevisionSource {
    id: String,
    branch: Option<String>,
}

/// A local preview. Opening it does not contact a remote.
#[derive(Clone, Debug)]
pub struct Plan {
    pub source_branch: Option<String>,
    pub source_id: Option<String>,
    pub remotes: Vec<String>,
    pub target: Option<Target>,
    pub destination_id: Option<String>,
    pub has_hook: bool,
    pub has_upstream: bool,
    pub can_set_upstream: bool,
    root: PathBuf,
    source_reference: Option<String>,
    revision: Option<RevisionSource>,
    exclusions: Vec<String>,
}

impl Plan {
    pub fn revision_source(&self) -> Option<&RevisionSource> {
        self.revision.as_ref()
    }

    pub fn selected_branch(&self) -> Option<&str> {
        self.source_reference
            .as_ref()
            .and(self.source_branch.as_deref())
    }
    pub fn new_branch(&self) -> bool {
        self.target.is_some() && self.destination_id.is_none()
    }

    pub fn source_label(&self) -> &str {
        if self.revision.is_none()
            && let Some(branch) = &self.source_branch
        {
            return branch;
        }
        self.source_id
            .as_deref()
            .map_or("HEAD", |id| &id[..8.min(id.len())])
    }

    fn require_repository(&self, repo: &Repository) -> Result<()> {
        if self.root != repo.root {
            return Err(GitError("The repository changed. Open Push again.".into()));
        }
        Ok(())
    }

    fn revisions(&self) -> Vec<u8> {
        let mut revisions = self.source_id.clone().unwrap_or_default();
        revisions.push('\n');
        for id in &self.exclusions {
            revisions.push('^');
            revisions.push_str(id);
            revisions.push('\n');
        }
        revisions.into_bytes()
    }
}

impl Repository {
    pub fn push_plan(&self, selected: Option<Target>) -> Result<Plan> {
        self.push_plan_source(None, None, selected)
    }

    pub fn push_plan_for_branch(&self, branch: &str, selected: Option<Target>) -> Result<Plan> {
        if !valid_ref_name(branch) {
            return Err(GitError(
                "Select a valid local branch before pushing.".into(),
            ));
        }
        self.push_plan_source(Some(branch), None, selected)
    }

    pub fn push_plan_for_revision(&self, id: &str) -> Result<Plan> {
        valid_oid(id)?;
        let output = self.run(
            [
                "for-each-ref",
                &format!("--contains={id}"),
                "--format=%(refname:strip=2)",
                "--sort=refname",
                "refs/heads/",
            ],
            None,
            REFS_LIMIT,
        )?;
        require_complete(output.truncated, "The local branch list")?;
        let branches = String::from_utf8_lossy(&output.stdout);
        let branch = self
            .current_branch()?
            .filter(|current| branches.lines().any(|branch| branch == current))
            .or_else(|| branches.lines().next().map(str::to_owned));
        self.push_plan_source(
            None,
            Some(RevisionSource {
                id: id.to_ascii_lowercase(),
                branch,
            }),
            None,
        )
    }

    pub fn retarget_revision_push(
        &self,
        source: RevisionSource,
        mut target: Option<Target>,
        choose_remote_mapping: bool,
    ) -> Result<Plan> {
        if choose_remote_mapping && let Some(selected) = target.take() {
            target = Some(self.choose_push_remote_for_branch(
                selected,
                false,
                source.branch.as_deref(),
            )?);
        }
        self.push_plan_source(None, Some(source), target)
    }

    fn push_plan_source(
        &self,
        branch: Option<&str>,
        revision: Option<RevisionSource>,
        selected: Option<Target>,
    ) -> Result<Plan> {
        let source_reference = branch.map(|name| format!("refs/heads/{name}"));
        let (source_branch, source_id) = if let Some(source) = &revision {
            let id = self.resolve_commit(&source.id)?;
            if id.as_ref() != Some(&source.id) {
                return Err(GitError("The selected commit no longer exists.".into()));
            }
            (source.branch.clone(), id)
        } else {
            let branch = match branch {
                Some(branch) => Some(branch.to_owned()),
                None => self.current_branch()?,
            };
            let id = self.resolve_commit(source_reference.as_deref().unwrap_or("HEAD"))?;
            if source_reference.is_some() && id.is_none() {
                return Err(GitError(
                    "The selected local branch no longer exists. Open Push again.".into(),
                ));
            }
            (branch, id)
        };
        let output = self.run(["remote"], None, REFS_LIMIT)?;
        require_complete(output.truncated, "The remote list")?;
        let remotes: Vec<_> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        let tracking_remote = source_branch
            .as_ref()
            .map(|branch| self.push_config(&format!("branch.{branch}.remote")))
            .transpose()?
            .flatten();
        let tracking_ref = source_branch
            .as_ref()
            .map(|branch| self.push_config(&format!("branch.{branch}.merge")))
            .transpose()?
            .flatten();
        let has_upstream = tracking_remote.is_some() && tracking_ref.is_some();
        let mut plan = Plan {
            source_branch,
            source_id,
            remotes,
            target: None,
            destination_id: None,
            has_hook: self.pre_push_hook()?,
            has_upstream,
            can_set_upstream: false,
            root: self.root.clone(),
            source_reference,
            revision,
            exclusions: Vec::new(),
        };
        if plan.source_id.is_none() {
            return Ok(plan);
        }
        let default_remote = tracking_remote
            .as_ref()
            .filter(|remote| plan.remotes.contains(remote))
            .or_else(|| plan.remotes.iter().find(|remote| *remote == "origin"))
            .or_else(|| plan.remotes.first());
        let mut from_push_spec = false;
        let target = match selected {
            Some(target) => Some(target),
            None => match default_remote {
                None => None,
                Some(remote) => {
                    let pushed_ref = plan
                        .source_branch
                        .as_ref()
                        .map(|branch| self.configured_push_ref(remote, branch))
                        .transpose()?
                        .flatten();
                    let branch = if let Some(reference) = pushed_ref {
                        from_push_spec = true;
                        reference
                            .strip_prefix("refs/heads/")
                            .or_else(|| reference.strip_prefix(&format!("refs/remotes/{remote}/")))
                            .unwrap_or(&reference)
                            .to_owned()
                    } else if tracking_remote.as_ref() == Some(remote) {
                        tracking_ref
                            .as_deref()
                            .and_then(|r| r.strip_prefix("refs/heads/"))
                            .map(str::to_owned)
                            .or_else(|| plan.source_branch.clone())
                            .map(Ok)
                            .unwrap_or_else(|| self.detached_push_branch(remote))?
                    } else if let Some(branch) = &plan.source_branch {
                        branch.clone()
                    } else if plan.revision.is_some()
                        && let Some(branch) = self.current_branch()?
                    {
                        branch
                    } else {
                        self.detached_push_branch(remote)?
                    };
                    Some(Target {
                        remote: remote.clone(),
                        branch,
                    })
                }
            },
        };
        if let Some(target) = target {
            if !plan.remotes.contains(&target.remote) {
                return Err(GitError("The selected remote does not exist.".into()));
            }
            self.run(["check-ref-format", &target.reference()], None, 4096)?;
            let local_ref = format!("refs/remotes/{}/{}", target.remote, target.branch);
            plan.destination_id = if target.reference().starts_with("refs/heads/") {
                self.resolve_commit(&local_ref)?
            } else {
                None
            };
            if let Some(id) = &plan.destination_id {
                plan.exclusions.push(id.clone());
            } else {
                let refs = self.run(
                    [
                        "for-each-ref",
                        "--format=%(objectname)",
                        &format!("refs/remotes/{}/", target.remote),
                    ],
                    None,
                    REFS_LIMIT,
                )?;
                require_complete(refs.truncated, "The remote reference list")?;
                plan.exclusions = String::from_utf8_lossy(&refs.stdout)
                    .lines()
                    .map(str::to_owned)
                    .collect();
                plan.exclusions.sort_unstable();
                plan.exclusions.dedup();
            }
            plan.target = Some(target);
            plan.can_set_upstream = plan.revision.is_none()
                && plan.source_branch.is_some()
                && plan.destination_id.is_some()
                && !from_push_spec;
        }
        Ok(plan)
    }

    pub fn choose_push_remote(&self, target: Target, branch_was_edited: bool) -> Result<Target> {
        let branch = self.current_branch()?;
        self.choose_push_remote_for_branch(target, branch_was_edited, branch.as_deref())
    }

    pub fn choose_push_remote_for_branch(
        &self,
        mut target: Target,
        branch_was_edited: bool,
        branch: Option<&str>,
    ) -> Result<Target> {
        if !branch_was_edited
            && let Some(source) = branch
            && let Some(reference) = self.configured_push_ref(&target.remote, source.trim())?
        {
            target.branch = reference
                .strip_prefix("refs/heads/")
                .or_else(|| reference.strip_prefix(&format!("refs/remotes/{}/", target.remote)))
                .unwrap_or(&reference)
                .to_owned();
        }
        Ok(target)
    }

    pub fn check_remote_url(&self, url: &str) -> Result<()> {
        if url.trim().is_empty() {
            return Err(GitError("Remote URL cannot be empty".into()));
        }
        // Only the exit status is needed. Drain the references without retaining them.
        self.run(["ls-remote", "--", url.trim()], None, 0)?;
        Ok(())
    }

    pub fn add_remote(&self, name: &str, url: &str) -> Result<()> {
        let name = name.trim();
        let url = url.trim();
        if name.is_empty() {
            return Err(GitError("Remote name cannot be empty".into()));
        }
        if !valid_ref_name(name) {
            return Err(GitError("Remote name contains illegal characters".into()));
        }
        if url.is_empty() {
            return Err(GitError("Remote URL cannot be empty".into()));
        }
        self.run(
            ["check-ref-format", &format!("refs/remotes/{name}/HEAD")],
            None,
            4096,
        )?;
        self.run(["remote", "add", "--", name, url], None, 64 * 1024)?;
        Ok(())
    }

    pub fn fetch_remote(&self, name: &str) -> Result<()> {
        self.run(
            ["fetch", "--recurse-submodules=no", "--prune", "--", name],
            None,
            64 * 1024,
        )?;
        Ok(())
    }

    pub fn push_page(&self, plan: &Plan, offset: usize) -> Result<(Vec<Commit>, bool)> {
        plan.require_repository(self)?;
        if plan.source_id.is_none() || plan.target.is_none() {
            return Ok((Vec::new(), false));
        }
        let available = if plan.new_branch() {
            NEW_BRANCH_LIMIT.saturating_sub(offset)
        } else {
            usize::MAX
        };
        if available == 0 {
            return Ok((Vec::new(), false));
        }
        let output = self.run(
            [
                "log".to_owned(),
                "--stdin".into(),
                format!("--skip={offset}"),
                format!("--max-count={}", (LOG_PAGE_SIZE + 1).min(available)),
                "--date=format-local:%d.%m.%Y at %H:%M".into(),
                "--format=%H%x00%P%x00%an%x00%ae%x00%ad%x00%s%x00%D%x00".into(),
            ],
            Some(&plan.revisions()),
            REFS_LIMIT,
        )?;
        require_complete(output.truncated, "The outgoing history page")?;
        let mut commits = parse_log(&output.stdout)?;
        let has_more = commits.len() > LOG_PAGE_SIZE;
        commits.truncate(LOG_PAGE_SIZE);
        Ok((commits, has_more))
    }

    /// Compose the outgoing commits in chronological order, as the Push tree does.
    pub fn push_changes(&self, plan: &Plan) -> Result<Vec<Change>> {
        plan.require_repository(self)?;
        if plan.source_id.is_none() || plan.target.is_none() {
            return Ok(Vec::new());
        }
        let mut args = vec![
            "log".to_owned(),
            "--stdin".into(),
            "--reverse".into(),
            "--topo-order".into(),
            "--format=".into(),
            "--name-status".into(),
            "--diff-merges=first-parent".into(),
            "-M".into(),
            "-z".into(),
        ];
        if plan.new_branch() {
            args.push(format!("--max-count={NEW_BRANCH_LIMIT}"));
        }
        let output = self.run(args, Some(&plan.revisions()), FILES_LIMIT)?;
        require_complete(output.truncated, "The outgoing file list")?;
        let mut changes = BTreeMap::<PathBuf, Change>::new();
        for mut change in parse_changes(&output.stdout)? {
            if let Some(original) = change.original_path.take() {
                match changes.remove(&original) {
                    Some(previous) if previous.index == b'A' => change.index = b'A',
                    Some(previous) => {
                        change.original_path = Some(previous.original_path.unwrap_or(original));
                    }
                    None => change.original_path = Some(original),
                }
            }
            if let Some(previous) = changes.remove(&change.path) {
                match (previous.index, change.index) {
                    (b'A', b'D') => continue,
                    (b'D', b'A') => change.index = b'M',
                    (b'A', _) => change.index = b'A',
                    (b'R', b'D') => {
                        change.path = previous.original_path.unwrap_or(change.path);
                    }
                    (b'R', _) => {
                        change.index = b'R';
                        change.original_path = previous.original_path;
                    }
                    _ => {}
                }
            }
            changes.insert(change.path.clone(), change);
        }
        Ok(changes.into_values().collect())
    }

    pub fn commit_changes(&self, id: &str) -> Result<Vec<Change>> {
        if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(GitError("Invalid commit ID.".into()));
        }
        let output = self.run(
            [
                "diff-tree",
                "--root",
                "--no-commit-id",
                "--name-status",
                "--diff-merges=first-parent",
                "-M",
                "-r",
                "-z",
                id,
            ],
            None,
            FILES_LIMIT,
        )?;
        require_complete(output.truncated, "The commit file list")?;
        parse_changes(&output.stdout)
    }

    pub fn push_previewed(&self, plan: &Plan, options: Options) -> Result<String> {
        match self.push_attempt(plan, options)? {
            Attempt::Complete(message) => Ok(message),
            Attempt::Rejected(rejected) => Err(GitError(rejected.message)),
        }
    }

    pub fn push_attempt(&self, plan: &Plan, options: Options) -> Result<Attempt> {
        plan.require_repository(self)?;
        let target = plan
            .target
            .as_ref()
            .ok_or_else(|| GitError("Define a remote before pushing.".into()))?;
        let source = plan
            .source_id
            .as_ref()
            .ok_or_else(|| GitError("Create a commit before pushing.".into()))?;
        let valid_source = if let Some(revision) = &plan.revision {
            source == &revision.id && self.resolve_commit(source)?.as_ref() == Some(source)
        } else if let Some(reference) = &plan.source_reference {
            self.resolve_commit(reference)?.as_ref() == Some(source)
        } else {
            self.push_source_is_current(plan)?
        };
        if !valid_source {
            return Err(GitError("The source changed. Open Push again.".into()));
        }
        let mut args = vec![
            "push".to_owned(),
            "--porcelain".into(),
            "--no-mirror".into(),
            match options.tags {
                Tags::Follow => "--follow-tags",
                Tags::None | Tags::All => "--no-follow-tags",
            }
            .into(),
        ];
        if options.tags == Tags::All {
            args.push("--tags".into());
        }
        if options.force {
            args.push(format!(
                "--force-with-lease={}:{}",
                target.reference(),
                plan.destination_id.as_deref().unwrap_or("")
            ));
        }
        if options.skip_hooks {
            args.push("--no-verify".into());
        }
        // The explicit, pinned refspec excludes other branches and unreviewed commits.
        args.extend([
            "--".into(),
            target.remote.clone(),
            format!("{source}:{}", target.reference()),
        ]);
        let captured = self.capture(args, 64 * 1024)?;
        if !captured.status.success() {
            if plan.revision.is_none()
                && !options.force
                && !captured.output.truncated
                && recovery::non_fast_forward(&captured.output.stdout, &target.reference())
                && self.tracks_push_target(plan)?
                && self.push_source_is_current(plan)?
            {
                return Ok(Attempt::Rejected(Box::new(Rejected {
                    plan: plan.clone(),
                    options,
                    message: captured.error().to_string(),
                    merge_commits: self.has_unpushed_merges(plan)?,
                    preferred: self.push_update_method(plan)?,
                })));
            }
            return Err(captured.error());
        }
        let output = captured.checked(false)?;
        let mut message = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if plan.revision.is_none()
            && (options.set_upstream || plan.new_branch() && !plan.has_upstream)
            && let Some(branch) = &plan.source_branch
            && target.reference().starts_with("refs/heads/")
        {
            let upstream = self
                .run(
                    ["config", &format!("branch.{branch}.remote"), &target.remote],
                    None,
                    4096,
                )
                .and_then(|_| {
                    self.run(
                        [
                            "config",
                            &format!("branch.{branch}.merge"),
                            &target.reference(),
                        ],
                        None,
                        4096,
                    )
                });
            if let Err(error) = upstream {
                message.push_str(&format!(
                    "\nPush succeeded. The upstream configuration failed: {error}"
                ));
            }
        }
        Ok(Attempt::Complete(message))
    }

    fn push_source_is_current(&self, plan: &Plan) -> Result<bool> {
        let branch = self.current_branch()?;
        Ok(branch == plan.source_branch && self.resolve_commit("HEAD")? == plan.source_id)
    }

    pub(crate) fn resolve_commit(&self, reference: &str) -> Result<Option<String>> {
        // --verify reports a missing revision through exit status 1 with --quiet.
        let output = self.run_optional(
            [
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{reference}^{{commit}}"),
            ],
            4096,
        )?;
        Ok(output.map(|output| String::from_utf8_lossy(&output.stdout).trim().into()))
    }

    fn push_config(&self, key: &str) -> Result<Option<String>> {
        let output = self.run_optional(["config", "--null", "--get-all", key], REFS_LIMIT)?;
        match output {
            Some(output) => {
                require_complete(output.truncated, "The push configuration")?;
                Ok(Some(
                    String::from_utf8_lossy(&output.stdout)
                        .trim_end_matches('\0')
                        .into(),
                ))
            }
            None => Ok(None),
        }
    }

    fn configured_push_ref(&self, remote: &str, branch: &str) -> Result<Option<String>> {
        let Some(specs) = self.push_config(&format!("remote.{remote}.push"))? else {
            return Ok(None);
        };
        let source = format!("refs/heads/{branch}");
        for spec in specs.split('\0') {
            let spec = spec.strip_prefix('+').unwrap_or(spec);
            if let Some((from, to)) = spec.split_once(':') {
                if from == source || from == branch {
                    return Ok(Some(if to.starts_with("refs/") {
                        to.to_owned()
                    } else {
                        format!("refs/heads/{to}")
                    }));
                }
                if let (Some((prefix, suffix)), Some((left, right))) =
                    (from.split_once('*'), to.split_once('*'))
                    && let Some(middle) = source
                        .strip_prefix(prefix)
                        .and_then(|s| s.strip_suffix(suffix))
                {
                    return Ok(Some(format!("{left}{middle}{right}")));
                }
            }
        }
        Ok(None)
    }

    fn detached_push_branch(&self, remote: &str) -> Result<String> {
        let mut branch = "detached".to_owned();
        let mut suffix = 1;
        while self
            .resolve_commit(&format!("refs/remotes/{remote}/{branch}"))?
            .is_some()
        {
            branch = format!("detached{suffix}");
            suffix += 1;
        }
        Ok(branch)
    }

    fn pre_push_hook(&self) -> Result<bool> {
        let output = self.run(
            [
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "hooks/pre-push",
            ],
            None,
            32 * 1024,
        )?;
        require_complete(output.truncated, "The hook path")?;
        let path =
            PathBuf::from(String::from_utf8_lossy(&output.stdout).trim_end_matches(['\r', '\n']));
        Ok(path.is_file())
    }
}

// These rules follow GitRefNameValidator from the pinned Rebased source.
pub fn valid_ref_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(['.', '-', '/'])
        && !text.ends_with(['.', '/'])
        && !text.ends_with(".lock")
        && !["..", "//", "./", "/.", "@{"]
            .iter()
            .any(|pattern| text.contains(pattern))
        && !text.chars().any(|c| {
            c.is_ascii_control()
                || matches!(c, ' ' | '~' | ':' | '^' | '?' | '*' | '"' | '[' | '\\')
        })
}

pub fn clean_branch_name(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut space = false;
    while let Some(ch) = chars.next() {
        if ch == '@' && chars.peek() == Some(&'{') {
            chars.next();
            continue;
        }
        if matches!(ch, '~' | ':' | '^' | '?' | '*' | '"' | '[' | '\\') {
            continue;
        }
        if ch == '/' {
            while output.ends_with('.') {
                output.pop();
            }
            if output.is_empty() || output.ends_with('/') {
                continue;
            }
        }
        if ch == '.' && (output.is_empty() || output.ends_with(['/', '.'])) {
            continue;
        }
        if ch == '-' && output.is_empty() {
            continue;
        }
        if ch == ' ' {
            if !space && !output.is_empty() {
                output.push('-');
            }
            space = true;
        } else {
            output.push(if ch.is_ascii_control() { '-' } else { ch });
            space = false;
        }
    }
    output
}

fn require_complete(truncated: bool, name: &str) -> Result<()> {
    if truncated {
        return Err(GitError(format!("{name} exceeds its memory limit.")));
    }
    Ok(())
}

fn parse_changes(bytes: &[u8]) -> Result<Vec<Change>> {
    let mut fields = bytes.split(|b| *b == 0).filter(|p| !p.is_empty());
    let mut changes = Vec::new();
    while let Some(status) = fields.next() {
        let status = status.trim_ascii_start();
        let Some(&kind) = status.first() else {
            continue;
        };
        if !matches!(kind, b'A' | b'D' | b'M' | b'R' | b'C' | b'T' | b'U') {
            return Err(GitError("Git returned an invalid outgoing change.".into()));
        }
        let mut next_path = || {
            fields
                .next()
                .ok_or_else(|| GitError("Git returned an incomplete outgoing change.".into()))
                .and_then(path_from_bytes)
        };
        let original_path = if matches!(kind, b'R' | b'C') {
            Some(next_path()?)
        } else {
            None
        };
        changes.push(Change {
            path: next_path()?,
            original_path,
            index: kind,
            worktree: b' ',
        });
    }
    Ok(changes)
}
