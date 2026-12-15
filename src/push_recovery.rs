use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UpdateMethod {
    #[default]
    Merge,
    Rebase,
}

pub enum Attempt {
    Complete(String),
    Rejected(Box<Rejected>),
}

pub struct Rejected {
    pub plan: Plan,
    pub options: Options,
    pub message: String,
    pub merge_commits: bool,
    pub preferred: UpdateMethod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebaseWarning {
    MergeCommits,
    PublishedCommits,
}

pub struct RebaseConfirmation {
    pub warning: RebaseWarning,
    approval: RebaseApproval,
}

#[derive(Clone)]
struct RebaseApproval {
    source: String,
    upstream: String,
    merge: bool,
    published: Vec<String>,
}

pub struct Recovery {
    pub rejected: Box<Rejected>,
    pub method: UpdateMethod,
    pub attempts: u8,
    merge_acknowledged: bool,
    approval: Option<RebaseApproval>,
}

impl Recovery {
    pub fn new(rejected: Box<Rejected>, method: UpdateMethod, merge_acknowledged: bool) -> Self {
        Self {
            rejected,
            method,
            attempts: 1,
            merge_acknowledged,
            approval: None,
        }
    }

    pub fn confirm(&mut self, confirmation: RebaseConfirmation) {
        self.approval = Some(confirmation.approval);
    }

    pub fn merge_instead(&mut self) {
        self.method = UpdateMethod::Merge;
        self.approval = None;
    }

    pub fn rejected_again(&mut self, rejected: Box<Rejected>) {
        self.rejected = rejected;
        self.approval = None;
        self.merge_acknowledged = false;
    }
}

pub enum UpdateResult {
    Updated(Box<Plan>),
    Confirmation(RebaseConfirmation),
}

pub(super) fn non_fast_forward(output: &[u8], destination: &str) -> bool {
    let text = String::from_utf8_lossy(output);
    let mut found = false;
    for line in text.lines().filter(|line| line.starts_with("!\t")) {
        let mut fields = line.splitn(3, '\t');
        fields.next();
        let Some((_, target)) = fields.next().and_then(|pair| pair.split_once(':')) else {
            return false;
        };
        let reason = fields.next().unwrap_or_default();
        if target != destination
            || !matches!(
                reason,
                "[rejected] (fetch first)" | "[rejected] (non-fast-forward)"
            )
        {
            return false;
        }
        found = true;
    }
    found
}

impl Repository {
    pub(super) fn tracks_push_target(&self, plan: &Plan) -> Result<bool> {
        let (Some(branch), Some(target)) = (&plan.source_branch, &plan.target) else {
            return Ok(false);
        };
        Ok(self
            .push_config(&format!("branch.{branch}.remote"))?
            .as_ref()
            == Some(&target.remote)
            && self
                .push_config(&format!("branch.{branch}.merge"))?
                .as_deref()
                == Some(target.reference().as_str()))
    }

    pub(super) fn push_update_method(&self, plan: &Plan) -> Result<UpdateMethod> {
        let branch = plan.source_branch.as_deref().unwrap_or_default();
        let value = self
            .push_config(&format!("branch.{branch}.rebase"))?
            .or(self.push_config("pull.rebase")?);
        Ok(
            if value.as_deref().is_some_and(|value| {
                matches!(value, "true" | "merges" | "preserve" | "interactive")
            }) {
                UpdateMethod::Rebase
            } else {
                UpdateMethod::Merge
            },
        )
    }

    pub(super) fn has_unpushed_merges(&self, plan: &Plan) -> Result<bool> {
        self.has_merge_changes(
            plan.source_id.as_deref().unwrap_or_default(),
            plan.destination_id.as_deref(),
        )
    }

    fn has_merge_changes(&self, source: &str, upstream: Option<&str>) -> Result<bool> {
        let mut args = vec![
            "log".to_owned(),
            "--merges".into(),
            "-c".into(),
            "-M".into(),
            "--format=".into(),
            "--name-only".into(),
            "-z".into(),
            source.to_owned(),
        ];
        if let Some(destination) = upstream {
            args.push(format!("^{destination}"));
        }
        args.push("--".into());
        Ok(self
            .run(args, None, 4096)?
            .stdout
            .iter()
            .any(|byte| !matches!(byte, 0 | b'\n' | b'\r')))
    }

    pub fn recover_rejected_push(&self, rejected: &Rejected, method: UpdateMethod) -> Result<Plan> {
        let recovery = Recovery::new(
            Box::new(Rejected {
                plan: rejected.plan.clone(),
                options: rejected.options,
                message: rejected.message.clone(),
                merge_commits: rejected.merge_commits,
                preferred: rejected.preferred,
            }),
            method,
            false,
        );
        match self.update_rejected_push(&recovery)? {
            UpdateResult::Updated(plan) => Ok(*plan),
            UpdateResult::Confirmation(_) => Err(GitError(
                "Rebase requires confirmation before updating this branch.".into(),
            )),
        }
    }

    pub fn update_rejected_push(&self, recovery: &Recovery) -> Result<UpdateResult> {
        let rejected = &recovery.rejected;
        let method = recovery.method;
        let plan = &rejected.plan;
        plan.require_repository(self)?;
        self.require_rejected_source(plan)?;
        if !self.tracks_push_target(plan)? {
            return Err(GitError(
                "The tracked branch changed. Open Push again.".into(),
            ));
        }
        if self.merge_in_progress()? || self.operation_in_progress()? {
            return Err(GitError(
                "Finish the current Git operation before updating the rejected push.".into(),
            ));
        }
        let target = plan
            .target
            .as_ref()
            .ok_or_else(|| GitError("The push target is unavailable.".into()))?;
        // Refresh the remote's configured branches before checking publication.
        self.run(
            ["fetch", "--no-tags", "--", &target.remote],
            None,
            64 * 1024,
        )?;
        self.require_rejected_source(plan)?;
        let fetched = self
            .resolve_commit("@{upstream}")?
            .ok_or_else(|| GitError("The remote branch is unavailable after fetch.".into()))?;
        if method == UpdateMethod::Rebase {
            let source = plan.source_id.as_deref().unwrap_or_default();
            if let Some(confirmation) = self.confirm_rebase(
                source,
                &fetched,
                recovery.approval.as_ref(),
                recovery.merge_acknowledged,
            )? {
                return Ok(UpdateResult::Confirmation(confirmation));
            }
        }
        self.require_rejected_source(plan)?;
        if !self.tracks_push_target(plan)? {
            return Err(GitError(
                "The tracked branch changed. Open Push again.".into(),
            ));
        }
        let upstream_name = format!(
            "{}/{}",
            target.remote,
            target
                .branch
                .strip_prefix("refs/heads/")
                .unwrap_or(&target.branch)
        );
        self.apply_update(
            self.update_command(method, &upstream_name, fetched),
            "Uncommitted changes before Update",
        )?;
        if self.changes()?.iter().any(Change::conflicted)
            || self.merge_in_progress()?
            || self.operation_in_progress()?
        {
            return Err(GitError(
                "Update left unresolved conflicts. Resolve them before pushing.".into(),
            ));
        }
        if self.current_branch()? != plan.source_branch {
            return Err(GitError(
                "The source branch changed during update. Open Push again.".into(),
            ));
        }
        Ok(UpdateResult::Updated(Box::new(
            self.push_plan(Some(target.clone()))?,
        )))
    }

    pub(crate) fn confirm_project_rebase(
        &self,
        source: &str,
        upstream: &str,
        confirmation: Option<&RebaseConfirmation>,
    ) -> Result<Option<RebaseConfirmation>> {
        self.confirm_rebase(
            source,
            upstream,
            confirmation.map(|value| &value.approval),
            false,
        )
    }

    fn confirm_rebase(
        &self,
        source: &str,
        upstream: &str,
        previous: Option<&RebaseApproval>,
        merge_acknowledged: bool,
    ) -> Result<Option<RebaseConfirmation>> {
        let mut approval = previous
            .filter(|approval| approval.source == source && approval.upstream == upstream)
            .cloned()
            .unwrap_or_else(|| RebaseApproval {
                source: source.into(),
                upstream: upstream.into(),
                merge: merge_acknowledged,
                published: Vec::new(),
            });
        if !approval.merge && self.has_merge_changes(source, Some(upstream))? {
            approval.merge = true;
            return Ok(Some(RebaseConfirmation {
                warning: RebaseWarning::MergeCommits,
                approval,
            }));
        }
        let published = self.published_rebase_commits(source, upstream)?;
        if !published.is_empty() && published != approval.published {
            approval.published = published;
            return Ok(Some(RebaseConfirmation {
                warning: RebaseWarning::PublishedCommits,
                approval,
            }));
        }
        Ok(None)
    }

    pub(crate) fn update_command(
        &self,
        method: UpdateMethod,
        upstream_name: &str,
        fetched: String,
    ) -> Vec<String> {
        match method {
            UpdateMethod::Merge => vec![
                "merge".to_owned(),
                "--no-edit".into(),
                "--no-autostash".into(),
                "--no-stat".into(),
                "-m".into(),
                format!("Merge remote-tracking branch '{upstream_name}'"),
                fetched,
            ],
            UpdateMethod::Rebase => vec![
                "rebase".to_owned(),
                "--no-autostash".into(),
                "--no-update-refs".into(),
                fetched,
            ],
        }
    }

    pub(crate) fn apply_update(
        &self,
        operation: Vec<String>,
        message: &str,
    ) -> Result<crate::git::Output> {
        let saved = self.save_operation_changes(message)?;
        let result = self.run(operation, None, 64 * 1024);
        if let Err(error) = result {
            if let Some(stash) = &saved {
                if !self.merge_in_progress()?
                    && !self.operation_in_progress()?
                    && !self.changes()?.iter().any(Change::conflicted)
                {
                    self.restore_update_changes(stash)
                        .map_err(|restore| GitError(format!("{error}\n{restore}")))?;
                } else {
                    return Err(GitError(format!(
                        "{error}\nLocal changes remain saved in stash {stash}. Restore them after the current operation."
                    )));
                }
            }
            return Err(error);
        }
        if let Some(stash) = saved {
            self.restore_update_changes(&stash)?;
        }
        result
    }

    fn published_rebase_commits(&self, source: &str, upstream: &str) -> Result<Vec<String>> {
        let output = self.run(
            [
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(symref)",
                "refs/remotes/",
            ],
            None,
            REFS_LIMIT,
        )?;
        require_complete(output.truncated, "The remote branch list")?;
        let remote_names = self.run(["remote"], None, REFS_LIMIT)?;
        require_complete(remote_names.truncated, "The remote list")?;
        let remote_names = String::from_utf8_lossy(&remote_names.stdout);
        let mut prefixes: Vec<_> = remote_names
            .lines()
            .map(|name| format!("refs/remotes/{name}/"))
            .collect();
        prefixes.sort_by_key(|prefix| std::cmp::Reverse(prefix.len()));
        let mut common = Vec::new();
        let mut inspected = std::collections::HashSet::new();
        for line in output
            .stdout
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
        {
            let fields: Vec<_> = line.split(|byte| *byte == 0).collect();
            if fields.len() != 3 {
                return Err(GitError("Git returned an invalid remote branch.".into()));
            }
            if !fields[2].is_empty() {
                continue;
            }
            let reference = String::from_utf8_lossy(fields[0]);
            let Some(branch) = prefixes
                .iter()
                .find_map(|prefix| reference.strip_prefix(prefix.as_str()))
            else {
                continue;
            };
            if crate::settings::PushPreferences::force_allowed(&Target {
                remote: String::new(),
                branch: branch.into(),
            }) {
                continue;
            }
            let remote = String::from_utf8_lossy(fields[1]);
            if !inspected.insert(remote.to_string()) {
                continue;
            }
            let Some(bases) =
                self.run_optional(["merge-base", "--all", source, remote.as_ref()], 64 * 1024)?
            else {
                continue;
            };
            require_complete(bases.truncated, "The shared commit list")?;
            for id in String::from_utf8_lossy(&bases.stdout).lines() {
                if !common.iter().any(|existing| existing == id) {
                    common.push(id.to_owned());
                }
            }
        }
        let mut published = Vec::new();
        for id in common {
            let output = self.run(
                ["rev-list", "--max-count=1", &id, &format!("^{upstream}")],
                None,
                4096,
            )?;
            if !output.stdout.is_empty() {
                published.push(id);
            }
        }
        published.sort();
        Ok(published)
    }

    fn require_rejected_source(&self, plan: &Plan) -> Result<()> {
        if plan.revision_source().is_some()
            || self.current_branch()?.as_deref() != plan.source_branch.as_deref()
            || self.resolve_commit("HEAD")? != plan.source_id
        {
            return Err(GitError("The source changed. Open Push again.".into()));
        }
        Ok(())
    }

    pub(crate) fn save_operation_changes(&self, message: &str) -> Result<Option<String>> {
        if !self.changes()?.iter().any(|change| !change.untracked()) {
            return Ok(None);
        }
        let previous = self.resolve_commit("refs/stash")?;
        self.require_saved_update_capacity()?;
        self.run(["stash", "push", "--message", message], None, 64 * 1024)?;
        let saved = self.resolve_commit("refs/stash")?;
        if saved == previous {
            return Err(GitError(
                "Git did not save the local changes. The operation stopped.".into(),
            ));
        }
        if let Some(id) = &saved {
            self.record_saved_update(id)?;
        }
        Ok(saved)
    }

    fn restore_update_changes(&self, stash: &str) -> Result<()> {
        self.restore_stash(stash, true, true)?;
        Ok(())
    }

    pub(crate) fn operation_in_progress(&self) -> Result<bool> {
        for name in [
            "rebase-merge",
            "rebase-apply",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "sequencer",
        ] {
            let output = self.run(
                ["rev-parse", "--path-format=absolute", "--git-path", name],
                None,
                32 * 1024,
            )?;
            require_complete(output.truncated, "The Git operation path")?;
            if PathBuf::from(String::from_utf8_lossy(&output.stdout).trim_end_matches(['\r', '\n']))
                .exists()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
