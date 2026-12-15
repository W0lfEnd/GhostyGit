use crate::{
    git::{GitError, Repository},
    navigation::{Branch, same_path},
    push::valid_ref_name,
};
use std::path::Path;

type Result<T> = std::result::Result<T, GitError>;
const OUTPUT_LIMIT: usize = 64 * 1024;

pub(crate) struct Tracking<'a> {
    pub remote: &'a str,
    pub source: &'a str,
    pub upstream: &'a str,
}

impl Tracking<'_> {
    pub(crate) fn fetch(&self, repo: &Repository, destination: Option<&str>) -> Result<&str> {
        let local_refspec = destination.map(|reference| format!("{}:{reference}", self.source));
        let safe_tracking = self
            .upstream
            .strip_prefix("refs/remotes/")
            .is_some_and(valid_ref_name)
            && repo
                .run_optional(
                    ["symbolic-ref", "--quiet", "--", self.upstream],
                    OUTPUT_LIMIT,
                )?
                .is_none();
        let tracking_refspec = safe_tracking.then(|| format!("+{}:{}", self.source, self.upstream));
        let mut args = vec![
            "fetch",
            "--atomic",
            "--no-tags",
            "--no-prune",
            "--no-recurse-submodules",
            "--refmap=",
            if destination.is_some() || safe_tracking {
                "--no-write-fetch-head"
            } else {
                "--write-fetch-head"
            },
            "--",
            self.remote,
        ];
        args.extend(local_refspec.as_deref());
        args.extend(tracking_refspec.as_deref());
        if local_refspec.is_none() && tracking_refspec.is_none() {
            args.push(self.source);
        }
        repo.run(args, None, OUTPUT_LIMIT)?;
        Ok(if safe_tracking {
            self.upstream
        } else {
            "FETCH_HEAD"
        })
    }
}

impl Repository {
    pub fn update_branch(&self, branch: &Branch) -> Result<String> {
        if !branch.current {
            return self.update_inactive_branch(branch);
        }
        if !branch.local
            || branch.tag
            || branch.reference.strip_prefix("refs/heads/") != Some(branch.name.as_str())
            || self.current_branch()?.as_deref() != Some(branch.name.as_str())
        {
            return Err(GitError(
                "The current branch changed. Reopen the branch menu and try again.".into(),
            ));
        }
        use crate::{push::UpdateMethod, settings::PushPreferences};
        let setting = PushPreferences::load(&self.root).update_method;
        let configured = |key: &str| self.run_optional(["config", "--get", key], OUTPUT_LIMIT);
        let mut args = vec!["pull", "--no-edit"];
        match setting {
            Some(UpdateMethod::Rebase) => args.push("--rebase"),
            Some(UpdateMethod::Merge) => args.push("--no-rebase"),
            None if configured(&format!("branch.{}.rebase", branch.name))?.is_none()
                && configured("pull.rebase")?.is_none() =>
            {
                args.push("--no-rebase")
            }
            None => {}
        }
        let previous = self.resolve_commit("HEAD")?;
        self.run(args, None, OUTPUT_LIMIT)?;
        Ok(update_message(
            &branch.name,
            previous == self.resolve_commit("HEAD")?,
        ))
    }

    pub fn update_inactive_branch(&self, branch: &Branch) -> Result<String> {
        if !branch.local
            || branch.tag
            || !valid_ref_name(&branch.name)
            || branch.reference.strip_prefix("refs/heads/") != Some(&branch.name)
        {
            return Err(GitError("Select a local branch to update.".into()));
        }
        let output = self.run(
            [
                "for-each-ref",
                "--count=1",
                "--format=%(refname)%00%(objectname)%00%(symref)%00%(HEAD)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(worktreepath)%00",
                "--",
                &branch.reference,
            ],
            None,
            OUTPUT_LIMIT,
        )?;
        if output.truncated {
            return Err(GitError(
                "The selected branch information exceeds its size limit.".into(),
            ));
        }
        let output = String::from_utf8(output.stdout)
            .map_err(|_| GitError("The selected branch information is not UTF-8.".into()))?;
        let fields: Vec<_> = output.split('\0').collect();
        let [
            reference,
            previous,
            symbolic,
            head,
            upstream,
            remote,
            source,
            worktree,
            "\n",
        ] = fields.as_slice()
        else {
            return Err(GitError(
                "The selected branch is no longer available.".into(),
            ));
        };
        if *reference != branch.reference || !symbolic.is_empty() {
            return Err(GitError(
                "The selected branch is no longer available.".into(),
            ));
        }
        if *head == "*" {
            return Err(GitError("Use Pull to update the current branch.".into()));
        }
        if !valid_ref_name(remote)
            || !source
                .strip_prefix("refs/heads/")
                .is_some_and(valid_ref_name)
        {
            return Err(GitError(format!(
                "Branch '{}' has no tracked remote branch.",
                branch.name
            )));
        }
        let tracking = Tracking {
            remote,
            source,
            upstream,
        };
        let result = if worktree.is_empty() {
            tracking.fetch(self, Some(&branch.reference)).map(drop)
        } else {
            self.update_linked_worktree(Path::new(worktree), &branch.name, previous, &tracking)
        };
        result.map_err(|error| {
            GitError(format!(
                "Could not update branch '{}'.\n{error}",
                branch.name
            ))
        })?;
        let current = self.resolve_commit(&branch.reference)?;
        Ok(update_message(
            &branch.name,
            current.as_deref() == Some(*previous),
        ))
    }

    fn update_linked_worktree(
        &self,
        path: &Path,
        branch: &str,
        previous: &str,
        tracking: &Tracking<'_>,
    ) -> Result<()> {
        let tree = Self::open(path)?;
        let metadata = self.metadata_directories()?;
        if same_path(&tree.root, &self.root)
            || !same_path(&tree.root, path)
            || !tree
                .metadata_directories()?
                .iter()
                .any(|directory| metadata.iter().any(|other| same_path(directory, other)))
        {
            return Err(GitError(
                "The branch is no longer in the selected worktree.".into(),
            ));
        }
        let check = || {
            if tree.current_branch()?.as_deref() != Some(branch)
                || tree.resolve_commit("HEAD")?.as_deref() != Some(previous)
            {
                return Err(GitError(
                    "The checked out branch in the other worktree changed.".into(),
                ));
            }
            if tree.merge_in_progress()? || tree.operation_in_progress()? {
                return Err(GitError(
                    "Finish the Git operation in the other worktree first.".into(),
                ));
            }
            Ok(())
        };
        check()?;
        let fetched = tracking.fetch(&tree, None)?;
        let commit = tree
            .resolve_commit(fetched)?
            .ok_or_else(|| GitError("The fetch produced no commit to merge.".into()))?;
        check()?;
        tree.run(
            ["merge", "--ff-only", "--no-autostash", "--", &commit],
            None,
            OUTPUT_LIMIT,
        )?;
        Ok(())
    }
}

fn update_message(branch: &str, up_to_date: bool) -> String {
    if up_to_date {
        format!("Branch '{branch}' is already up to date.")
    } else {
        format!("Updated branch '{branch}'.")
    }
}
