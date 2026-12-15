use crate::{
    branch_update::Tracking,
    git::{GitError, Repository, valid_oid},
    navigation::same_path,
    push::{RebaseConfirmation, UpdateMethod, valid_ref_name},
};
use std::path::PathBuf;

type Result<T> = std::result::Result<T, GitError>;
const OUTPUT_LIMIT: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub branch: String,
    root: PathBuf,
    upstream: String,
    head: String,
    remote: String,
    source: String,
}

impl Plan {
    pub fn upstream_name(&self) -> &str {
        self.upstream
            .strip_prefix("refs/remotes/")
            .unwrap_or(&self.upstream)
    }
}

pub enum Operation {
    Update {
        method: UpdateMethod,
        skip_dialog: bool,
        approval: Option<Box<RebaseConfirmation>>,
    },
    Reset,
}

pub enum Outcome {
    Complete(String),
    Confirm(Box<RebaseConfirmation>),
}

impl Repository {
    pub fn project_update_plan(&self) -> Result<Option<Plan>> {
        let Some(branch) = self.current_branch()? else {
            return Ok(None);
        };
        let reference = format!("refs/heads/{branch}");
        let output = self.run(
            [
                "for-each-ref",
                "--count=1",
                "--format=%(refname)%00%(objectname)%00%(HEAD)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)%00",
                "--",
                &reference,
            ],
            None,
            OUTPUT_LIMIT,
        )?;
        if output.truncated {
            return Err(GitError(
                "The upstream information exceeds its size limit.".into(),
            ));
        }
        let text = std::str::from_utf8(&output.stdout)
            .map_err(|_| GitError("The upstream information is not UTF-8.".into()))?;
        let mut fields = text.split('\0');
        let [
            Some(current),
            Some(head),
            Some("*"),
            Some(upstream),
            Some(remote),
            Some(source),
        ] = std::array::from_fn(|_| fields.next())
        else {
            return Ok(None);
        };
        if current != reference
            || upstream.is_empty()
            || !valid_ref_name(remote)
            || !source
                .strip_prefix("refs/heads/")
                .is_some_and(valid_ref_name)
        {
            return Ok(None);
        }
        valid_oid(head)?;
        Ok(Some(Plan {
            branch,
            root: self.root.clone(),
            upstream: upstream.into(),
            head: head.into(),
            remote: remote.into(),
            source: source.into(),
        }))
    }

    pub fn update_project(&self, plan: &Plan, operation: &Operation) -> Result<Outcome> {
        self.require_project_update(plan)?;
        let tracking = Tracking {
            remote: &plan.remote,
            source: &plan.source,
            upstream: &plan.upstream,
        };
        let fetched = tracking.fetch(self, None)?;
        let upstream = self
            .resolve_commit(fetched)?
            .ok_or_else(|| GitError("The fetch did not return the tracked commit.".into()))?;
        self.require_project_update(plan)?;
        let result = match operation {
            Operation::Reset => {
                if upstream == plan.head {
                    return Ok(Outcome::Complete("Already up to date.".into()));
                }
                self.run(
                    [
                        "checkout",
                        "--no-track",
                        "-B",
                        &plan.branch,
                        &upstream,
                        "--",
                    ],
                    None,
                    OUTPUT_LIMIT,
                )?;
                return Ok(Outcome::Complete(format!(
                    "Reset '{}' to '{}'.",
                    plan.branch,
                    plan.upstream_name()
                )));
            }
            Operation::Update {
                method, approval, ..
            } => {
                let ancestry =
                    self.capture(["merge-base", "--is-ancestor", &upstream, &plan.head], 4096)?;
                if ancestry.status.success() {
                    return Ok(Outcome::Complete("Already up to date.".into()));
                }
                if ancestry.status.code() != Some(1) {
                    return Err(GitError(
                        String::from_utf8_lossy(&ancestry.stderr).trim().to_owned(),
                    ));
                }
                if *method == UpdateMethod::Rebase
                    && let Some(confirmation) =
                        self.confirm_project_rebase(&plan.head, &upstream, approval.as_deref())?
                {
                    return Ok(Outcome::Confirm(Box::new(confirmation)));
                }
                self.require_project_update(plan)?;
                self.apply_update(
                    self.update_command(*method, plan.upstream_name(), upstream),
                    "Uncommitted changes before Update",
                )?
            }
        };
        let message = String::from_utf8_lossy(&result.stdout);
        let message = message.trim();
        Ok(Outcome::Complete(if message.is_empty() {
            "Update completed.".into()
        } else {
            message.into()
        }))
    }

    fn require_project_update(&self, plan: &Plan) -> Result<()> {
        if !same_path(&self.root, &plan.root) || self.project_update_plan()?.as_ref() != Some(plan)
        {
            return Err(GitError(
                "The current branch or its upstream changed. Open Update Project again.".into(),
            ));
        }
        if self.merge_in_progress()? || self.operation_in_progress()? {
            return Err(GitError(
                "Finish the current Git operation before updating.".into(),
            ));
        }
        Ok(())
    }
}
