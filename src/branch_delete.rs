use crate::{
    git::{GitError, Repository, valid_oid},
    navigation::{Branch, same_path},
};
use std::path::PathBuf;

type Result<T> = std::result::Result<T, GitError>;

pub struct RestoreOutcome {
    pub message: String,
    pub warning: bool,
}

#[derive(Clone, Debug)]
pub struct DeletedBranch {
    pub root: PathBuf,
    pub name: String,
    pub id: String,
    pub unmerged: bool,
    pub warning: Option<String>,
    base: Option<(String, String)>,
    upstream: Vec<(String, Vec<String>)>,
    pub tracked: Option<TrackedBranch>,
}

#[derive(Clone, Debug)]
pub struct TrackedBranch {
    pub remote: String,
    pub reference: String,
    local_ref: String,
    id: String,
}

impl DeletedBranch {
    pub fn base_label(&self) -> Option<&str> {
        self.base.as_ref().map(|(label, _)| label.as_str())
    }
    pub fn message(&self) -> String {
        let mut message = format!("Deleted branch {}.", self.name);
        if self.unmerged {
            message.push_str(" Unmerged commits were discarded.");
        }
        if let Some(warning) = &self.warning {
            message.push_str(&format!(" {warning}"));
        }
        message
    }
}

impl Repository {
    pub fn delete_local_branch(&self, branch: &Branch) -> Result<DeletedBranch> {
        if !branch.local || branch.tag || branch.reference != format!("refs/heads/{}", branch.name)
        {
            return Err(GitError("Select a local branch to delete.".into()));
        }
        let current = self.branches()?;
        let selected = current
            .iter()
            .find(|item| item.reference == branch.reference)
            .ok_or_else(|| GitError("The branch was removed. Reopen the branch menu.".into()))?;
        if selected.current {
            return Err(GitError("The current branch cannot be deleted.".into()));
        }
        let mut upstream: Vec<(String, Vec<String>)> = Vec::new();
        for suffix in ["remote", "merge"] {
            let key = format!("branch.{}.{suffix}", selected.name);
            if let Some(output) =
                self.run_optional(["config", "--null", "--get-all", &key], 4 * 1024)?
            {
                if output.truncated {
                    return Err(GitError(
                        "The upstream configuration exceeds its size limit.".into(),
                    ));
                }
                let values = String::from_utf8(output.stdout)
                    .map_err(|_| GitError("The upstream configuration is not UTF-8.".into()))?;
                if values.bytes().filter(|byte| *byte == 0).count() > 32 {
                    return Err(GitError(
                        "The upstream configuration has too many values.".into(),
                    ));
                }
                upstream.push((
                    key,
                    values.split_terminator('\0').map(str::to_owned).collect(),
                ));
            }
        }
        let tracked = (|| {
            let [(_, remotes), (_, merges)] = upstream.as_slice() else {
                return None;
            };
            let [remote] = remotes.as_slice() else {
                return None;
            };
            let [reference] = merges.as_slice() else {
                return None;
            };
            let name = reference.strip_prefix("refs/heads/")?;
            if !crate::push::valid_ref_name(remote)
                || !crate::push::valid_ref_name(name)
                || !crate::settings::PushPreferences::branch_force_allowed(name)
                || selected.upstream.is_empty()
                || !selected.upstream.starts_with(&format!("{remote}/"))
                || current.iter().any(|other| {
                    other.local
                        && other.name != selected.name
                        && other.upstream == selected.upstream
                })
            {
                return None;
            }
            let local_ref = format!("refs/remotes/{}", selected.upstream);
            let id = current
                .iter()
                .find(|item| item.reference == local_ref)?
                .id
                .clone();
            Some(TrackedBranch {
                remote: remote.clone(),
                reference: reference.clone(),
                local_ref,
                id,
            })
        })();
        let abbreviation = format!("core.abbrev={}", selected.id.len());
        let mut result = self.capture(
            [
                "-c",
                &abbreviation,
                "branch",
                "--delete",
                "--",
                &selected.name,
            ],
            64 * 1024,
        )?;
        let unmerged = !result.status.success()
            && String::from_utf8_lossy(&result.stderr).contains("not fully merged");
        let base = if unmerged {
            let error = String::from_utf8_lossy(&result.stderr);
            let upstream = error.lines().find_map(|line| {
                let (prefix, _) = line.split_once("', even though it is merged to")?;
                prefix
                    .rsplit_once('\'')
                    .map(|(_, reference)| reference.to_owned())
            });
            let reference = if let Some(upstream) = upstream {
                upstream
            } else if let Some(name) = self.current_branch()? {
                format!("refs/heads/{name}")
            } else {
                let output = self.run(["rev-parse", "--verify", "HEAD"], None, 4096)?;
                String::from_utf8_lossy(&output.stdout).trim().to_owned()
            };
            let label = reference
                .strip_prefix("refs/heads/")
                .or_else(|| reference.strip_prefix("refs/remotes/"))
                .unwrap_or(&reference)
                .to_owned();
            Some((label, reference))
        } else {
            None
        };
        if unmerged {
            // Git performs worktree checks again, including linked worktrees.
            result = self.capture(
                [
                    "-c",
                    &abbreviation,
                    "branch",
                    "--delete",
                    "--force",
                    "--",
                    &selected.name,
                ],
                64 * 1024,
            )?;
        }
        let deleted_id = String::from_utf8_lossy(&result.output.stdout)
            .lines()
            .find_map(|line| {
                let (_, suffix) = line.rsplit_once("(was ")?;
                let id = suffix.split_once(')')?.0;
                valid_oid(id).ok().map(|()| id.to_owned())
            });
        let warning = if !result.status.success() {
            let error = result.checked(false).err().expect("failed branch deletion");
            if deleted_id.is_none()
                || self
                    .branches()?
                    .iter()
                    .any(|item| item.reference == branch.reference)
            {
                return Err(error);
            }
            Some(format!("Git reported an error after deletion: {error}"))
        } else {
            let warning = String::from_utf8_lossy(&result.stderr).trim().to_owned();
            (!warning.is_empty()).then(|| format!("Git reported a deletion warning: {warning}"))
        };
        Ok(DeletedBranch {
            root: self.root.clone(),
            name: selected.name.clone(),
            id: deleted_id.unwrap_or_else(|| selected.id.clone()),
            unmerged,
            base,
            warning,
            upstream,
            tracked,
        })
    }

    pub fn delete_tracked_branch(&self, deleted: &DeletedBranch) -> Result<String> {
        let target = deleted
            .tracked
            .as_ref()
            .ok_or_else(|| GitError("This deletion has no tracked remote branch.".into()))?;
        if !same_path(&self.root, &deleted.root) {
            return Err(GitError(
                "Open the original repository to delete the tracked branch.".into(),
            ));
        }
        let tracking = target
            .local_ref
            .strip_prefix("refs/remotes/")
            .unwrap_or_default();
        if self.branches()?.iter().any(|branch| {
            branch.local && (branch.name == deleted.name || branch.upstream == tracking)
        }) {
            return Err(GitError(
                "The local branch was restored or another branch tracks this target.".into(),
            ));
        }
        self.push_branch_deletion(&target.remote, &target.reference, &target.id)?;
        Ok(format!("Deleted remote branch '{tracking}'."))
    }

    pub fn delete_remote_branch(&self, branch: &Branch) -> Result<String> {
        if branch.local
            || branch.tag
            || branch.reference.strip_prefix("refs/remotes/") != Some(&branch.name)
        {
            return Err(GitError("Select a remote branch to delete.".into()));
        }
        let remotes = self.run(["remote"], None, 64 * 1024)?;
        if remotes.truncated {
            return Err(GitError("The remote list exceeds its size limit.".into()));
        }
        let names = String::from_utf8_lossy(&remotes.stdout);
        let remote = names
            .lines()
            .filter(|remote| crate::push::valid_ref_name(remote))
            .filter(|remote| {
                branch
                    .name
                    .strip_prefix(remote)
                    .is_some_and(|suffix| suffix.starts_with('/'))
            })
            .max_by_key(|remote| remote.len())
            .ok_or_else(|| GitError("The remote is no longer configured.".into()))?;
        let fetch = self
            .run_optional(
                [
                    "config",
                    "--null",
                    "--get-all",
                    &format!("remote.{remote}.fetch"),
                ],
                64 * 1024,
            )?
            .ok_or_else(|| GitError("The remote has no configured fetch mapping.".into()))?;
        if fetch.truncated {
            return Err(GitError(
                "The remote fetch mapping exceeds its size limit.".into(),
            ));
        }
        let fetch = std::str::from_utf8(&fetch.stdout)
            .map_err(|_| GitError("The remote fetch mapping is not UTF-8.".into()))?;
        let mut sources = fetch
            .split_terminator('\0')
            .filter_map(|spec| fetch_source(spec, &branch.reference))
            .collect::<Vec<_>>();
        sources.sort_unstable();
        sources.dedup();
        let [source] = sources.as_slice() else {
            return Err(GitError(
                "The selected branch does not identify a single remote branch.".into(),
            ));
        };
        self.push_branch_deletion(remote, source, &branch.id)?;
        Ok(format!("Deleted remote branch '{}'.", branch.name))
    }

    fn push_branch_deletion(&self, remote: &str, reference: &str, id: &str) -> Result<()> {
        valid_oid(id)?;
        if !crate::push::valid_ref_name(remote)
            || !reference.strip_prefix("refs/heads/").is_some_and(|name| {
                crate::push::valid_ref_name(name)
                    && crate::settings::PushPreferences::branch_force_allowed(name)
            })
        {
            return Err(GitError(
                "This remote branch is protected from deletion.".into(),
            ));
        }
        self.run(
            [
                "push",
                "--porcelain",
                &format!("--force-with-lease={reference}:{id}"),
                "--",
                remote,
                &format!(":{reference}"),
            ],
            None,
            64 * 1024,
        )?;
        Ok(())
    }

    pub fn deleted_branch_revisions(&self, deleted: &DeletedBranch) -> Result<Vec<String>> {
        if !same_path(&self.root, &deleted.root) {
            return Err(GitError(
                "Open the original repository to view these commits.".into(),
            ));
        }
        let (_, reference) = deleted
            .base
            .as_ref()
            .ok_or_else(|| GitError("This branch has no discarded unmerged commits.".into()))?;
        valid_oid(&deleted.id)?;
        let output = self.run(
            [
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{reference}^{{commit}}"),
            ],
            None,
            4096,
        )?;
        let base = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        valid_oid(&base)?;
        Ok(vec![deleted.id.clone(), format!("^{base}")])
    }

    pub fn restore_deleted_branch(&self, deleted: &DeletedBranch) -> Result<RestoreOutcome> {
        if !same_path(&self.root, &deleted.root) || !crate::push::valid_ref_name(&deleted.name) {
            return Err(GitError(
                "Open the original repository before restoring this branch.".into(),
            ));
        }
        valid_oid(&deleted.id)?;
        self.run(
            ["branch", "--no-track", "--", &deleted.name, &deleted.id],
            None,
            64 * 1024,
        )?;
        for (key, values) in &deleted.upstream {
            for (index, value) in values.iter().enumerate() {
                let mode = if index == 0 { "--replace-all" } else { "--add" };
                if let Err(error) = self.run(["config", mode, "--", key, value], None, 64 * 1024) {
                    return Ok(RestoreOutcome {
                        message: format!(
                            "Restored branch {}, but its upstream was not fully restored: {error}",
                            deleted.name
                        ),
                        warning: true,
                    });
                }
            }
        }
        Ok(RestoreOutcome {
            message: format!("Restored branch {}.", deleted.name),
            warning: false,
        })
    }
}

fn fetch_source(spec: &str, reference: &str) -> Option<String> {
    let (source, destination) = spec.trim_start_matches('+').split_once(':')?;
    if let Some((prefix, suffix)) = destination.split_once('*') {
        let middle = reference.strip_prefix(prefix)?.strip_suffix(suffix)?;
        let (source_prefix, source_suffix) = source.split_once('*')?;
        Some(format!("{source_prefix}{middle}{source_suffix}"))
    } else if destination == reference {
        Some(source.to_owned())
    } else {
        None
    }
}
