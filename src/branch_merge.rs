use crate::{
    git::{GitError, Repository},
    navigation::{Branch, same_path},
};
use std::path::PathBuf;

type Result<T> = std::result::Result<T, GitError>;

#[derive(Clone, Debug)]
pub struct Plan {
    pub root: PathBuf,
    pub source: Branch,
    pub current: String,
    pub head: String,
    pub source_commit: String,
    source_object: String,
}

#[derive(Clone, Debug)]
pub struct SmartMerge {
    pub plan: Plan,
    pub paths: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Continuation {
    pub plan: Plan,
    saved: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DeleteOffer {
    pub root: PathBuf,
    pub branch: Branch,
}

pub struct Outcome {
    pub message: String,
    pub warning: bool,
    pub conflicts: bool,
    pub resume: Option<Continuation>,
    pub delete_offer: Option<DeleteOffer>,
}

pub enum Attempt {
    Complete(Outcome),
    Smart(SmartMerge),
}

impl Repository {
    fn require_merge_ready(&self) -> Result<()> {
        if self.merge_in_progress()?
            || self.operation_in_progress()?
            || self.changes()?.iter().any(|change| change.conflicted())
        {
            return Err(GitError(
                "Finish the current Git operation and resolve conflicts before merging.".into(),
            ));
        }
        Ok(())
    }

    fn merge_object(&self, reference: &str) -> Result<String> {
        let output = self.run(
            ["rev-parse", "--verify", "--end-of-options", reference],
            None,
            4096,
        )?;
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        crate::git::valid_oid(&id)?;
        Ok(id)
    }

    pub fn merge_branch(&self, source: &Branch, expected_current: &str) -> Result<Attempt> {
        self.require_merge_ready()?;
        let namespace = if source.tag {
            "refs/tags/"
        } else if source.local {
            "refs/heads/"
        } else {
            "refs/remotes/"
        };
        if !crate::push::valid_ref_name(&source.name)
            || source.reference != format!("{namespace}{}", source.name)
        {
            return Err(GitError("Select a branch or tag to merge.".into()));
        }
        let current = self.current_branch()?.unwrap_or_else(|| "HEAD".into());
        if current != expected_current {
            return Err(GitError(
                "The current branch changed. Reopen the branch menu.".into(),
            ));
        }
        if source.local && !source.tag && source.name == current {
            return Err(GitError("Select another branch to merge.".into()));
        }
        let head = self
            .resolve_commit("HEAD")?
            .ok_or_else(|| GitError("Create the first commit before merging.".into()))?;
        let source_object = self.merge_object(&source.reference)?;
        let source_commit = self
            .resolve_commit(&source.reference)?
            .ok_or_else(|| GitError("The selected reference does not point to a commit.".into()))?;
        let plan = Plan {
            root: self.root.clone(),
            source: source.clone(),
            current,
            head,
            source_commit,
            source_object,
        };
        self.perform_branch_merge(plan, None, true)
    }

    pub fn smart_merge_branch(&self, smart: &SmartMerge) -> Result<Outcome> {
        self.require_merge_ready()?;
        self.require_merge_plan(&smart.plan)?;
        let saved = self.save_operation_changes("Uncommitted changes before Merge")?;
        match self.perform_branch_merge(smart.plan.clone(), saved, false)? {
            Attempt::Complete(outcome) => Ok(outcome),
            Attempt::Smart(_) => unreachable!("smart merge cannot request another confirmation"),
        }
    }

    fn require_merge_plan(&self, plan: &Plan) -> Result<()> {
        self.require_merge_target(plan)?;
        if self.merge_object(&plan.source.reference)? != plan.source_object {
            return Err(GitError(
                "The merge source or current branch changed. Reopen the branch menu.".into(),
            ));
        }
        Ok(())
    }

    fn require_merge_target(&self, plan: &Plan) -> Result<()> {
        if !same_path(&self.root, &plan.root)
            || self.current_branch()?.unwrap_or_else(|| "HEAD".into()) != plan.current
            || self.resolve_commit("HEAD")?.as_deref() != Some(&plan.head)
        {
            return Err(GitError(
                "The current merge target changed. Review the current Git operation.".into(),
            ));
        }
        Ok(())
    }

    fn perform_branch_merge(
        &self,
        plan: Plan,
        saved: Option<String>,
        allow_smart: bool,
    ) -> Result<Attempt> {
        let mut args = vec!["merge", "--no-edit", "--no-stat"];
        if !allow_smart {
            args.push("--no-autostash");
        }
        args.extend(["--", &plan.source.reference]);
        let result = self.capture(args, 64 * 1024)?;
        let conflicted = self.changes()?.iter().any(|change| change.conflicted());
        if conflicted {
            let resume = self.merge_in_progress()?.then(|| Continuation {
                plan: plan.clone(),
                saved,
            });
            return Ok(Attempt::Complete(Outcome {
                message: format!(
                    "Merge {} into {} has unresolved conflicts.",
                    plan.source.name, plan.current
                ),
                warning: true,
                conflicts: true,
                resume,
                delete_offer: None,
            }));
        }
        if !result.status.success() {
            let error = result.error();
            if allow_smart
                && error.0.contains(
                    "Your local changes to the following files would be overwritten by merge",
                )
            {
                let tracked: Vec<_> = self
                    .changes()?
                    .into_iter()
                    .filter(|change| !change.untracked())
                    .collect();
                let mut paths = Vec::new();
                let mut in_paths = false;
                for line in error.0.lines() {
                    if line.contains(
                        "Your local changes to the following files would be overwritten by merge:",
                    ) {
                        in_paths = true;
                        continue;
                    }
                    if in_paths {
                        if let Some(path) = line.strip_prefix('\t') {
                            paths.push(decode_error_path(path)?);
                        } else {
                            break;
                        }
                    }
                }
                if paths.is_empty() {
                    paths = tracked.into_iter().map(|change| change.path).collect();
                }
                return Ok(Attempt::Smart(SmartMerge { plan, paths }));
            }
            if let Some(saved) = saved {
                if !self.merge_in_progress()? && !self.operation_in_progress()? {
                    self.restore_stash(&saved, true, true)
                        .map_err(|restore| GitError(format!("{error}\n{restore}")))?;
                } else {
                    return Err(GitError(format!(
                        "{error}\nLocal changes remain saved in stash {saved}. Restore them after the current operation."
                    )));
                }
            }
            return Err(error);
        }
        self.complete_branch_merge(plan, saved)
            .map(Attempt::Complete)
    }

    pub fn finish_branch_merge(&self, continuation: &Continuation) -> Result<Outcome> {
        let plan = &continuation.plan;
        self.require_merge_target(plan)?;
        if self.resolve_commit("MERGE_HEAD")?.as_deref() != Some(&plan.source_commit) {
            return Err(GitError(
                "The pending merge changed. Review the current Git operation.".into(),
            ));
        }
        if self.changes()?.iter().any(|change| change.conflicted()) {
            return Err(GitError(
                "Resolve all conflicts before completing the merge.".into(),
            ));
        }
        self.run(["commit", "--no-edit"], None, 64 * 1024)?;
        self.complete_branch_merge(plan.clone(), continuation.saved.clone())
    }

    fn complete_branch_merge(&self, plan: Plan, saved: Option<String>) -> Result<Outcome> {
        let changed = self.resolve_commit("HEAD")?.as_deref() != Some(&plan.head);
        let mut message = if changed {
            format!("Merged {} into {}.", plan.source.name, plan.current)
        } else {
            "Already up to date.".into()
        };
        let mut warning = false;
        if let Some(saved) = saved
            && let Err(error) = self.restore_stash(&saved, true, true)
        {
            warning = true;
            message.push_str(&format!(
                " Local changes remain saved in stash {saved}: {error}"
            ));
        }
        let conflicts = self.changes()?.iter().any(|change| change.conflicted());
        let delete_offer = (plan.source.local
            && !plan.source.tag
            && !matches!(plan.source.name.as_str(), "main" | "master"))
        .then_some(DeleteOffer {
            root: plan.root,
            branch: plan.source,
        });
        Ok(Outcome {
            message,
            warning,
            conflicts,
            resume: None,
            delete_offer,
        })
    }
}

fn decode_error_path(text: &str) -> Result<PathBuf> {
    let Some(text) = text
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
    else {
        return Ok(PathBuf::from(text));
    };
    let mut bytes = Vec::with_capacity(text.len());
    let mut source = text.bytes();
    while let Some(byte) = source.next() {
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        let byte = source
            .next()
            .ok_or_else(|| GitError("Git returned an incomplete quoted path.".into()))?;
        bytes.push(match byte {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'v' => 11,
            b'0'..=b'7' => {
                let second = source
                    .next()
                    .filter(|byte| matches!(byte, b'0'..=b'7'))
                    .ok_or_else(|| GitError("Git returned an invalid quoted path.".into()))?;
                let third = source
                    .next()
                    .filter(|byte| matches!(byte, b'0'..=b'7'))
                    .ok_or_else(|| GitError("Git returned an invalid quoted path.".into()))?;
                ((byte - b'0') as u16 * 64 + (second - b'0') as u16 * 8 + (third - b'0') as u16)
                    as u8
            }
            other => other,
        });
    }
    crate::git::path_from_bytes(&bytes)
}
