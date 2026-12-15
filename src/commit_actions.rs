use crate::git::{DIFF_LIMIT, GitError, Repository, valid_oid};
use crate::settings::PushPreferences;
use std::{ffi::OsString, path::PathBuf};

const COMMIT_MESSAGE_LIMIT: usize = 1024 * 1024;
const HISTORY_EDIT_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
    Keep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    CherryPick,
    Revert,
    Reset(ResetMode),
}

#[derive(Clone, Debug)]
pub struct Prepared {
    pub root: std::path::PathBuf,
    pub operation: Operation,
    pub id: String,
    pub head: String,
    pub branch: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryEdit {
    Undo,
    Reword,
}

#[derive(Clone, Debug)]
pub struct HistoryEditPlan {
    root: PathBuf,
    branch: Option<String>,
    head: String,
    id: String,
    // Newest first, including the selected commit.
    commits: Vec<String>,
    pub kind: HistoryEdit,
    pub original_message: String,
    pub author: String,
    pub initial_commit: bool,
}

impl HistoryEditPlan {
    pub fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug)]
pub enum HistoryEditResult {
    Undone {
        message: String,
        paths: Vec<PathBuf>,
    },
    Reworded {
        id: String,
    },
}

struct CommitContent {
    tree: String,
    parents: Vec<String>,
    author_name: String,
    author_email: String,
    author_date: String,
    message: String,
}

impl Repository {
    pub fn prepare_commit_operation(
        &self,
        operation: Operation,
        id: &str,
        branch: &str,
    ) -> Result<Prepared, GitError> {
        valid_oid(id)?;
        if self.current_branch()?.as_deref().unwrap_or("HEAD") != branch {
            return Err(GitError(
                "The current branch changed. Open the commit menu again.".into(),
            ));
        }
        self.resolve_commit(id)?
            .ok_or_else(|| GitError("The selected commit is unavailable.".into()))?;
        let head = self
            .resolve_commit("HEAD")?
            .ok_or_else(|| GitError("The repository has no commits.".into()))?;
        Ok(Prepared {
            root: self.root.clone(),
            operation,
            id: id.into(),
            head,
            branch: branch.into(),
        })
    }
    pub fn commit_patch(&self, id: &str) -> Result<String, GitError> {
        valid_oid(id)?;
        let output = self.run(
            [
                "show",
                "--format=",
                "--binary",
                "--no-ext-diff",
                "--no-textconv",
                id,
                "--",
            ],
            None,
            DIFF_LIMIT,
        )?;
        if output.truncated {
            return Err(GitError("The patch exceeds its memory limit.".into()));
        }
        String::from_utf8(output.stdout)
            .map_err(|_| GitError("The patch contains invalid UTF-8.".into()))
    }

    pub fn export_commit_patch(&self, id: &str, path: &std::path::Path) -> Result<(), GitError> {
        let patch = self.commit_patch(id)?;
        std::fs::write(path, patch)?;
        Ok(())
    }

    pub fn new_commit_tag(&self, name: &str, id: &str) -> Result<String, GitError> {
        valid_oid(id)?;
        if !crate::push::valid_ref_name(name) {
            return Err(GitError("Enter a valid tag name.".into()));
        }
        self.run(["tag", "--", name, id], None, 64 * 1024)?;
        Ok(format!("Created tag {name}."))
    }

    pub fn apply_commit_operation(
        &self,
        operation: Operation,
        id: &str,
        expected_head: &str,
        expected_branch: &str,
    ) -> Result<String, GitError> {
        valid_oid(id)?;
        valid_oid(expected_head)?;
        if self.resolve_commit("HEAD")?.as_deref() != Some(expected_head)
            || self.current_branch()?.as_deref().unwrap_or("HEAD") != expected_branch
        {
            return Err(GitError(
                "The current branch changed. Open the commit menu again.".into(),
            ));
        }
        if self.merge_in_progress()? || self.operation_in_progress()? {
            return Err(GitError("Finish the current Git operation first.".into()));
        }
        if !matches!(operation, Operation::Reset(_)) && !self.changes()?.is_empty() {
            return Err(GitError(
                "Commit, stash, or shelve local changes first.".into(),
            ));
        }
        let (command, option, message) = match operation {
            Operation::CherryPick => ("cherry-pick", "--", "Cherry-picked commit"),
            Operation::Revert => ("revert", "--no-edit", "Reverted commit"),
            Operation::Reset(mode) => (
                "reset",
                match mode {
                    ResetMode::Soft => "--soft",
                    ResetMode::Mixed => "--mixed",
                    ResetMode::Hard => "--hard",
                    ResetMode::Keep => "--keep",
                },
                "Reset current branch to",
            ),
        };
        self.run([command, option, id], None, 128 * 1024)?;
        Ok(format!("{message} {}.", &id[..8]))
    }

    pub fn history_edit_availability(&self, id: &str) -> Result<(bool, bool), GitError> {
        valid_oid(id)?;
        let Some(head) = self.resolve_commit("HEAD")? else {
            return Ok((false, false));
        };
        let is_head = head == id;
        if !is_head {
            let ancestry = self.capture(["merge-base", "--is-ancestor", id, &head], 4096)?;
            if ancestry.status.code() == Some(1) {
                return Ok((false, false));
            }
            ancestry.checked(false)?;
        }
        if self.protected_commit_branch(id)?.is_some() {
            return Ok((false, false));
        }
        Ok((is_head, true))
    }

    pub fn prepare_history_edit(
        &self,
        kind: HistoryEdit,
        id: &str,
        expected_branch: &str,
    ) -> Result<HistoryEditPlan, GitError> {
        valid_oid(id)?;
        let branch = self.current_branch()?;
        if branch.as_deref().unwrap_or("HEAD") != expected_branch {
            return Err(history_edit_stale());
        }
        let head = self
            .resolve_commit("HEAD")?
            .ok_or_else(|| GitError("The repository has no commits.".into()))?;
        if kind == HistoryEdit::Undo && id != head {
            return Err(GitError(
                "The selected commit is not the last in the current branch.".into(),
            ));
        }
        self.check_history_edit_state(id)?;
        let original = self.commit_content(id)?;
        if kind == HistoryEdit::Undo && original.parents.len() != 1 {
            return Err(GitError(
                "Undo Commit requires a commit with one parent.".into(),
            ));
        }
        if id != head && original.parents.len() > 1 {
            return Err(GitError(
                "Only the HEAD merge commit can be reworded.".into(),
            ));
        }
        let commits = if id == head {
            vec![head.clone()]
        } else {
            self.linear_history_to(&head, id)?
        };
        Ok(HistoryEditPlan {
            root: self.root.clone(),
            branch,
            head,
            id: id.to_owned(),
            commits,
            kind,
            original_message: original.message,
            author: original.author_name,
            initial_commit: original.parents.is_empty(),
        })
    }

    pub fn apply_history_edit(
        &self,
        plan: HistoryEditPlan,
        message: Option<String>,
    ) -> Result<HistoryEditResult, GitError> {
        self.validate_history_edit(&plan)?;
        match plan.kind {
            HistoryEdit::Undo => {
                let original = self.commit_content(&plan.id)?;
                let parent = original
                    .parents
                    .first()
                    .ok_or_else(|| GitError("The selected commit has no parent.".into()))?;
                let paths = self.commit_files(&plan.id)?;
                self.move_history_edit_tip(&plan, parent, true)?;
                Ok(HistoryEditResult::Undone {
                    message: plan.original_message,
                    paths,
                })
            }
            HistoryEdit::Reword => {
                let mut message = message
                    .filter(|text| !text.trim().is_empty() && !text.contains('\0'))
                    .ok_or_else(|| GitError("Enter a commit message.".into()))?;
                if !message.ends_with('\n') {
                    message.push('\n');
                }
                if message.len() > COMMIT_MESSAGE_LIMIT {
                    return Err(GitError(
                        "The commit message exceeds its size limit.".into(),
                    ));
                }
                if message == plan.original_message {
                    return Ok(HistoryEditResult::Reworded { id: plan.id });
                }
                let signing = self
                    .run_optional(["config", "--type=bool", "--get", "commit.gpgsign"], 4096)?
                    .is_some_and(|output| output.stdout.trim_ascii() == b"true");
                let mut original = self.commit_content(&plan.id)?;
                original.message = message;
                let edited = self.write_commit_content(&original, signing)?;
                let mut tip = edited.clone();
                for id in plan.commits.iter().rev().skip(1) {
                    let mut content = self.commit_content(id)?;
                    content.parents[0] = tip;
                    tip = self.write_commit_content(&content, signing)?;
                }
                self.check_history_edit_state(&plan.id)?;
                self.move_history_edit_tip(&plan, &tip, false)?;
                Ok(HistoryEditResult::Reworded { id: edited })
            }
        }
    }

    pub fn validate_history_edit(&self, plan: &HistoryEditPlan) -> Result<(), GitError> {
        self.check_history_edit_tip(plan)?;
        self.check_history_edit_state(&plan.id)
    }

    fn protected_commit_branch(&self, id: &str) -> Result<Option<String>, GitError> {
        let output = self.run(
            [
                "for-each-ref",
                &format!("--contains={id}"),
                "--format=%(refname:lstrip=2)",
                "refs/remotes/",
            ],
            None,
            DIFF_LIMIT,
        )?;
        if output.truncated {
            return Err(GitError(
                "The remote branch list exceeds its size limit.".into(),
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .find(|name| {
                name.split_once('/')
                    .is_some_and(|(_, branch)| !PushPreferences::branch_force_allowed(branch))
            })
            .map(str::to_owned))
    }

    fn check_history_edit_state(&self, id: &str) -> Result<(), GitError> {
        if self.merge_in_progress()? || self.operation_in_progress()? {
            return Err(GitError("Finish the current Git operation first.".into()));
        }
        if let Some(remote) = self.protected_commit_branch(id)? {
            return Err(GitError(format!(
                "The selected commit was pushed to the protected branch {remote}."
            )));
        }
        Ok(())
    }

    fn check_history_edit_tip(&self, plan: &HistoryEditPlan) -> Result<(), GitError> {
        if self.root != plan.root
            || self.current_branch()? != plan.branch
            || self.resolve_commit("HEAD")?.as_ref() != Some(&plan.head)
        {
            return Err(history_edit_stale());
        }
        Ok(())
    }

    fn move_history_edit_tip(
        &self,
        plan: &HistoryEditPlan,
        target: &str,
        save_original: bool,
    ) -> Result<(), GitError> {
        self.check_history_edit_tip(plan)?;
        let reference = plan
            .branch
            .as_ref()
            .map_or_else(|| "HEAD".into(), |branch| format!("refs/heads/{branch}"));
        // Use the branch that was confirmed and compare its old tip atomically.
        let mut input = format!(
            "option no-deref\nupdate {reference} {target} {}\n",
            plan.head
        );
        let reason = if save_original {
            input.push_str(&format!("update ORIG_HEAD {}\n", plan.head));
            "reset: undo commit"
        } else {
            "commit (reword): edit commit message"
        };
        self.run(
            ["update-ref", "-m", reason, "--stdin"],
            Some(input.as_bytes()),
            4096,
        )?;
        Ok(())
    }

    fn linear_history_to(&self, head: &str, selected: &str) -> Result<Vec<String>, GitError> {
        let output = self.run(
            [
                "rev-list",
                "--first-parent",
                "--parents",
                &format!("--max-count={HISTORY_EDIT_LIMIT}"),
                head,
                &format!("^{selected}"),
                "--",
            ],
            None,
            COMMIT_MESSAGE_LIMIT,
        )?;
        let mut commits = Vec::new();
        let history = String::from_utf8_lossy(&output.stdout);
        let mut expected = head;
        for line in history.lines() {
            let mut values = line.split_ascii_whitespace();
            let (Some(id), Some(parent), None) = (values.next(), values.next(), values.next())
            else {
                break;
            };
            if id != expected {
                break;
            }
            commits.push(id.to_owned());
            if parent == selected {
                commits.push(selected.to_owned());
                return Ok(commits);
            }
            expected = parent;
        }
        if output.truncated || commits.len() == HISTORY_EDIT_LIMIT {
            return Err(GitError(
                "The commit is beyond the history editing limit.".into(),
            ));
        }
        Err(GitError(
            "The selected commit is outside the editable linear history of HEAD.".into(),
        ))
    }

    fn commit_content(&self, id: &str) -> Result<CommitContent, GitError> {
        let output = self.run(
            [
                "show",
                "--no-patch",
                "--no-show-signature",
                "--no-notes",
                "--encoding=UTF-8",
                "--format=format:%T%x00%P%x00%an%x00%ae%x00%aI%x00%B",
                id,
                "--",
            ],
            None,
            COMMIT_MESSAGE_LIMIT,
        )?;
        if output.truncated {
            return Err(GitError(
                "The commit message exceeds its size limit.".into(),
            ));
        }
        let text = String::from_utf8(output.stdout)
            .map_err(|_| GitError("The commit details could not be converted to UTF-8.".into()))?;
        let fields: Vec<_> = text.splitn(6, '\0').collect();
        let [tree, parents, name, email, date, message] = fields.as_slice() else {
            return Err(GitError("The Git commit details are incomplete.".into()));
        };
        valid_oid(tree)?;
        let parents = parents
            .split_ascii_whitespace()
            .map(|id| valid_oid(id).map(|()| id.to_owned()))
            .collect::<Result<_, _>>()?;
        Ok(CommitContent {
            tree: (*tree).into(),
            parents,
            author_name: (*name).into(),
            author_email: (*email).into(),
            author_date: (*date).into(),
            message: (*message).into(),
        })
    }

    fn write_commit_content(
        &self,
        content: &CommitContent,
        signing: bool,
    ) -> Result<String, GitError> {
        let mut args = vec![
            OsString::from("-c"),
            "i18n.commitEncoding=UTF-8".into(),
            "commit-tree".into(),
            content.tree.clone().into(),
        ];
        for parent in &content.parents {
            args.extend([OsString::from("-p"), parent.into()]);
        }
        if signing {
            args.push("--gpg-sign".into());
        }
        args.extend([OsString::from("-F"), "-".into()]);
        let output = self.commit_tree_as_author(
            args,
            content.message.as_bytes(),
            [
                &content.author_name,
                &content.author_email,
                &content.author_date,
            ],
        )?;
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        valid_oid(&id)?;
        Ok(id)
    }
}

fn history_edit_stale() -> GitError {
    GitError("The current branch changed. Open the commit menu again.".into())
}
