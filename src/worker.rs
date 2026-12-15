use crate::{
    cancellation::Cancellation,
    changes,
    diff::Document,
    git::{Change, GitError, Repository, Snapshot, SyncOperation},
    history::{Page, Relative, Store},
    project_update::{
        Operation as ProjectUpdate, Outcome as ProjectUpdateOutcome, Plan as ProjectUpdatePlan,
    },
    push::{
        Attempt as PushAttempt, Options as PushOptions, Plan as PushPlan, RebaseConfirmation,
        Recovery as PushRecovery, Rejected as RejectedPush, Target as PushTarget, UpdateMethod,
        UpdateResult,
    },
    settings::PushPreferences,
    watch::{Listener, Monitor},
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicU64, mpsc},
    thread,
};

pub enum Request {
    Open(PathBuf),
    RestoreRecent,
    OpenWithDraft(PathBuf, String),
    LoadProjectUpdate,
    UpdateProject(Box<ProjectUpdatePlan>, ProjectUpdate),
    SaveDraft {
        message: String,
        revision: u64,
        current: Arc<AtomicU64>,
    },
    Refresh,
    RefreshAtCommit(String),
    Status,
    More(usize),
    DeletedHistory(Arc<crate::branch_delete::DeletedBranch>),
    HistoryPages(Vec<usize>),
    LogRelatives {
        row: usize,
        id: String,
        parent: bool,
    },
    LogJump {
        row: usize,
        id: String,
    },
    Search(String),
    FilterLog(crate::log_filter::Filters),
    LogUsers,
    LogPathDirectory(PathBuf, usize),
    CommitFiles(String),
    SelectedCommitChanges(Vec<std::ops::Range<usize>>),
    SelectedChangeDiff(Arc<crate::commit_selection::FileChange>),
    CompareWorkingTree(crate::navigation::Branch),
    ComparisonDiff(
        Arc<crate::branch_compare::Plan>,
        Arc<crate::branch_compare::FileChange>,
        bool,
        Option<crate::branch_compare::Stamp>,
    ),
    PrepareComparisonGet(
        Arc<crate::branch_compare::Plan>,
        Vec<crate::branch_compare::FileChange>,
    ),
    ApplyComparisonGet(Box<crate::branch_get::Prepared>, bool),
    WorkingDiff(Change),
    ApplyWorkingBlock(Arc<crate::editor_file::Version>, String, String),
    PrepareRollback(Vec<Change>),
    ApplyRollback(Box<crate::rollback::Prepared>, Vec<usize>, bool),
    AddToVcs(Vec<Change>),
    DeleteWorkingFiles(Vec<Change>),
    CopyPaths(Vec<PathBuf>),
    CommitDiff(String, PathBuf),
    RevisionDiff(PathBuf, crate::revision_browser::Entry),
    Commit {
        paths: Vec<PathBuf>,
        message: String,
        amend: bool,
        push: bool,
        confirmed_exclusions: Option<Vec<PathBuf>>,
    },
    Sync(SyncOperation),
    PushOpen(Option<PushTarget>),
    PushOpenBranch(String, Option<PushTarget>),
    PushOpenRevision(String),
    PushRetargetRevision {
        source: crate::push::RevisionSource,
        target: Option<PushTarget>,
        choose_remote_mapping: bool,
    },
    PushChooseRemote(PushTarget, bool),
    PushChooseRemoteFromBranch(String, PushTarget, bool),
    CheckRemote {
        url: String,
    },
    AddRemote {
        name: String,
        url: String,
        fetch: bool,
    },
    CancelRemote,
    PushPages(Vec<usize>),
    PushFiles(Option<String>),
    ClosePush,
    Push {
        plan: Box<PushPlan>,
        options: PushOptions,
        remember_force: bool,
    },
    RecoverPush {
        rejected: Box<RejectedPush>,
        method: UpdateMethod,
        remember: bool,
    },
    ResumePush(Box<PushRecovery>),
    LoadPreferences,
    SavePreferences {
        method: UpdateMethod,
        automatic: bool,
    },
    Stashes,
    CreateStash(crate::stash::CreateOptions, String),
    RemoveStashes(crate::stash::Removal),
    Shelves,
    Shelve {
        changes: Vec<Change>,
        message: String,
        expected_branch: String,
    },
    ApplyShelf(crate::shelf::Shelf, bool, String),
    DeleteShelf(crate::shelf::Shelf),
    RestoreShelf(crate::shelf::Shelf),
    RenameShelf(crate::shelf::Shelf, String),
    StashFiles(String),
    StashDiff(String, PathBuf),
    RestoreStash {
        id: String,
        entry: Option<crate::stash::Stash>,
        pop: bool,
        reinstate_index: bool,
        finish: bool,
        branch: Option<String>,
        expected_branch: String,
    },
    Conflicts,
    MergeFile(Box<crate::conflict::Conflict>),
    AcceptConflict(Box<crate::conflict::Conflict>, crate::conflict::Side),
    SaveMergeFile(Arc<crate::conflict::MergeFile>, String),
    Navigation(String, Option<crate::branch_menu::Preferences>),
    ProjectDirectory(PathBuf, usize),
    ProjectFile(PathBuf),
    SaveProjectFile(Arc<crate::editor_file::Version>, Arc<String>),
    RefreshEditor(u64, Arc<crate::editor_file::Version>),
    ReloadEditor(u64, Arc<crate::editor_file::Version>),
    EditorConflictDiff(u64, PathBuf, Arc<String>, u64),
    RefreshEditorConflictDiff(u64, Arc<String>, Arc<String>, u64),
    CheckoutBranch(crate::navigation::Branch),
    MergeBranch(crate::navigation::Branch, String),
    SmartMerge(Box<crate::branch_merge::SmartMerge>),
    FinishBranchMerge(Box<crate::branch_merge::Continuation>),
    RenameBranch(crate::navigation::Branch, String, bool),
    DeleteBranch(crate::navigation::Branch),
    DeleteTrackedBranch(Arc<crate::branch_delete::DeletedBranch>),
    DeleteRemoteBranch(crate::navigation::Branch),
    UpdateBranch(crate::navigation::Branch),
    RestoreBranch(Arc<crate::branch_delete::DeletedBranch>),
    NewBranch(String, bool, Option<String>),
    CheckoutRevision(String),
    CommitPatch(String, PathBuf),
    PrepareCommitOperation(crate::commit_actions::Operation, String, String),
    ApplyCommitOperation(crate::commit_actions::Prepared),
    HistoryEditAvailability(String),
    PrepareHistoryEdit(crate::commit_actions::HistoryEdit, String, String),
    ApplyHistoryEdit(Arc<crate::commit_actions::HistoryEditPlan>, Option<String>),
    NewCommitTag(String, String),
    NewWorktree(PathBuf, String),
    CloneRepository(String, PathBuf),
    InitializeRepository(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Snapshot,
    History,
    Selection,
    Diff,
    Mutation,
    Status,
    PushPlan,
    PushHistory,
    PushSelection,
    Remote,
    Preferences,
    Stashes,
    StashSelection,
    Conflicts,
    MergeFile,
    Navigation,
    ProjectDirectory,
    ProjectFile,
    Draft,
    LogUsers,
    LogPathDirectory,
    CopyPaths,
    CommitContext,
    EditorRefresh,
    EditorConflictDiff,
    EditorSave,
    CommitPreview,
    LogNavigation,
}

pub const KIND_COUNT: usize = 28;

impl Request {
    pub fn opens_repository(&self) -> bool {
        matches!(
            self,
            Self::RestoreRecent | Self::Open(_) | Self::OpenWithDraft(..)
        )
    }

    pub fn kind(&self) -> Kind {
        match self {
            Self::RestoreRecent
            | Self::Open(_)
            | Self::OpenWithDraft(..)
            | Self::Refresh
            | Self::RefreshAtCommit(_)
            | Self::Search(_)
            | Self::FilterLog(_) => Kind::Snapshot,
            Self::SaveDraft { .. } => Kind::Draft,
            Self::Status => Kind::Status,
            Self::More(_) | Self::HistoryPages(_) | Self::DeletedHistory(_) => Kind::History,
            Self::LogRelatives { .. } | Self::LogJump { .. } => Kind::LogNavigation,
            Self::CommitFiles(_) | Self::SelectedCommitChanges(_) | Self::CompareWorkingTree(_) => {
                Kind::Selection
            }
            Self::CommitDiff(..) | Self::RevisionDiff(..) => Kind::CommitPreview,
            Self::WorkingDiff(_) | Self::StashDiff(..) | Self::SelectedChangeDiff(_) => Kind::Diff,
            Self::ComparisonDiff(..) => Kind::Diff,
            Self::Commit { .. }
            | Self::PrepareRollback(..)
            | Self::ApplyRollback(..)
            | Self::ApplyWorkingBlock(..)
            | Self::AddToVcs(..)
            | Self::DeleteWorkingFiles(..)
            | Self::PrepareComparisonGet(..)
            | Self::ApplyComparisonGet(..)
            | Self::Sync(_)
            | Self::UpdateProject(..)
            | Self::Push { .. }
            | Self::RecoverPush { .. }
            | Self::ResumePush(_)
            | Self::SavePreferences { .. }
            | Self::RestoreStash { .. }
            | Self::CreateStash(..)
            | Self::RemoveStashes(_)
            | Self::Shelve { .. }
            | Self::ApplyShelf(..)
            | Self::DeleteShelf(_)
            | Self::RestoreShelf(_)
            | Self::RenameShelf(..)
            | Self::AcceptConflict(..)
            | Self::SaveMergeFile(..) => Kind::Mutation,
            Self::SaveProjectFile(..) => Kind::EditorSave,
            Self::CheckoutBranch(_)
            | Self::MergeBranch(..)
            | Self::SmartMerge(_)
            | Self::FinishBranchMerge(_)
            | Self::RenameBranch(..)
            | Self::DeleteBranch(..)
            | Self::DeleteTrackedBranch(..)
            | Self::DeleteRemoteBranch(..)
            | Self::UpdateBranch(_)
            | Self::RestoreBranch(..)
            | Self::NewBranch(..)
            | Self::ApplyCommitOperation(_)
            | Self::ApplyHistoryEdit(..)
            | Self::NewCommitTag(..)
            | Self::CheckoutRevision(_)
            | Self::NewWorktree(..)
            | Self::CloneRepository(..)
            | Self::InitializeRepository(_) => Kind::Mutation,
            Self::PushOpen(_)
            | Self::PushOpenBranch(..)
            | Self::PushOpenRevision(_)
            | Self::PushRetargetRevision { .. }
            | Self::PushChooseRemote(..)
            | Self::PushChooseRemoteFromBranch(..)
            | Self::ClosePush => Kind::PushPlan,
            Self::PushPages(_) => Kind::PushHistory,
            Self::PushFiles(_) => Kind::PushSelection,
            Self::CheckRemote { .. } | Self::AddRemote { .. } | Self::CancelRemote => Kind::Remote,
            Self::LoadPreferences | Self::LoadProjectUpdate => Kind::Preferences,
            Self::Stashes | Self::Shelves => Kind::Stashes,
            Self::StashFiles(_) => Kind::StashSelection,
            Self::Conflicts => Kind::Conflicts,
            Self::MergeFile(_) => Kind::MergeFile,
            Self::Navigation(..) => Kind::Navigation,
            Self::ProjectDirectory(..) => Kind::ProjectDirectory,
            Self::ProjectFile(_) => Kind::ProjectFile,
            Self::RefreshEditor(..) | Self::ReloadEditor(..) => Kind::EditorRefresh,
            Self::EditorConflictDiff(..) | Self::RefreshEditorConflictDiff(..) => {
                Kind::EditorConflictDiff
            }
            Self::LogUsers => Kind::LogUsers,
            Self::LogPathDirectory(..) => Kind::LogPathDirectory,
            Self::CopyPaths(..) => Kind::CopyPaths,
            Self::CommitPatch(..)
            | Self::PrepareCommitOperation(..)
            | Self::HistoryEditAvailability(_)
            | Self::PrepareHistoryEdit(..) => Kind::CommitContext,
        }
    }

    fn mutating(&self) -> bool {
        matches!(self.kind(), Kind::Mutation | Kind::EditorSave)
            || matches!(self, Self::AddRemote { .. })
    }

    fn progress(&self) -> Option<(String, crate::progress::Presentation)> {
        use crate::progress::Presentation::{Background, Modal};
        if let Self::RemoveStashes(removal) = self
            && let Some(selected) = removal.selected()
        {
            return Some((format!("Removing Stash {}…", selected.selector), Modal));
        }
        let (title, presentation) = match self {
            Self::CreateStash(..) => ("Stashing changes…", Background),
            Self::RemoveStashes(_) => ("Clearing stashes…", Modal),
            Self::RestoreStash { .. } => ("Unstashing…", Modal),
            Self::Shelve { .. } => ("Shelving Changes", Background),
            Self::ApplyShelf(..) => ("Unshelving Changes", Background),
            Self::Sync(SyncOperation::Fetch) => ("Fetching…", Background),
            Self::Sync(SyncOperation::Pull) | Self::UpdateProject(..) => ("Updating", Background),
            Self::UpdateBranch(_) => ("Updating branches…", Background),
            Self::DeleteTrackedBranch(_) | Self::DeleteRemoteBranch(_) => {
                ("Deleting Remote Branch", Background)
            }
            Self::Sync(SyncOperation::Push) | Self::Push { .. } => ("Pushing…", Background),
            Self::RecoverPush { .. } | Self::ResumePush(_) => ("Updating and Pushing", Background),
            Self::CloneRepository(..) => ("Cloning", Background),
            Self::InitializeRepository(_) => ("Creating Repository", Background),
            Self::Commit { .. } => ("Committing", Background),
            Self::ApplyHistoryEdit(plan, _) => (
                match plan.kind {
                    crate::commit_actions::HistoryEdit::Undo => "Undoing Last Commit…",
                    crate::commit_actions::HistoryEdit::Reword => "Editing Commit Message…",
                },
                Background,
            ),
            Self::PrepareRollback(..) => ("Loading Changes", Background),
            Self::ApplyRollback(..) => ("Rolling Back Changes", Background),
            Self::AddToVcs(..) => ("Adding Files to Git", Background),
            Self::Open(_) | Self::OpenWithDraft(..) => ("Loading Repository", Background),
            Self::Refresh | Self::RefreshAtCommit(_) | Self::Status => {
                ("Refreshing Changes", Background)
            }
            Self::FilterLog(_) | Self::Search(_) | Self::More(_) => {
                ("Applying Filters", Background)
            }
            Self::ApplyCommitOperation(prepared) => (
                match prepared.operation {
                    crate::commit_actions::Operation::CherryPick => "Cherry-Picking",
                    crate::commit_actions::Operation::Revert => "Reverting Commits",
                    crate::commit_actions::Operation::Reset(_) => "Resetting HEAD",
                },
                Background,
            ),
            Self::NewCommitTag(..) => ("Creating Tag", Background),
            Self::CompareWorkingTree(_) => ("Comparing Branches", Background),
            Self::LogRelatives { .. } => ("Finding Related Commits", Background),
            Self::LogJump { .. } => ("Loading Commit", Background),
            Self::CheckRemote { .. } => ("Checking Repository", Background),
            Self::MergeBranch(..) | Self::SmartMerge(_) | Self::FinishBranchMerge(_) => {
                ("Merging", Background)
            }
            _ => return None,
        };
        Some((title.to_owned(), presentation))
    }
}

pub enum Response {
    NoRecentRepository,
    Cancelled,
    Snapshot(
        Repository,
        Snapshot,
        Arc<Page>,
        Option<Result<Listener, String>>,
        Vec<usize>,
        Option<String>,
        Option<HistoryFocus>,
    ),
    Status(Vec<Change>, Vec<usize>),
    History(Vec<Arc<Page>>, usize, bool),
    HistoryReset(Arc<Page>, bool, crate::log_filter::Filters),
    LogRelatives(Vec<Relative>),
    LogJump(Arc<Page>, usize, bool),
    LogUsers(Arc<crate::log_filter::Users>),
    LogPathDirectory(crate::navigation::Directory),
    Files(Vec<crate::git::CommitFile>),
    SelectedChanges(Vec<crate::commit_selection::FileChange>),
    WorkingComparison(
        crate::branch_compare::Comparison,
        crate::branch_compare::Preferences,
        crate::branch_compare::ComparisonTree,
    ),
    Diff(Document),
    WorkingPreview(Box<crate::working_diff::Preview>),
    WorkingBlockApplied,
    CommitPreview(Document),
    ComparisonDiff(Option<Document>, crate::branch_compare::Stamp),
    ComparisonGetPrepared(Box<crate::branch_get::Prepared>),
    ComparisonGetFinished(Option<crate::branch_compare::Comparison>, Option<String>),
    RollbackPrepared(Box<crate::rollback::Prepared>),
    RollbackFinished,
    WorkingFilesDeleted(usize),
    CopyPaths(crate::copy_path::Paths),
    CommitPatch(String),
    CommitOperationPrepared(crate::commit_actions::Prepared),
    HistoryEditAvailability(String, (bool, bool)),
    HistoryEditPrepared(Box<crate::commit_actions::HistoryEditPlan>),
    HistoryEditApplied(crate::commit_actions::HistoryEditResult),
    PushPlan(PushPlan, Arc<Page>, bool, PushPreferences),
    PushHistory(Vec<Arc<Page>>, usize, bool),
    PushFiles(Vec<Change>),
    PushClosed,
    RemoteChecked,
    RemoteAdded(Option<String>),
    RemoteCancelled,
    MergeExcluded {
        excluded: Vec<PathBuf>,
        retry: Box<Request>,
    },
    PushRejected(Box<RejectedPush>),
    RebaseConfirmation(Box<PushRecovery>, Box<RebaseConfirmation>),
    Preferences(PushPreferences),
    ProjectUpdatePrompt(Option<Box<ProjectUpdatePlan>>, PushPreferences),
    ProjectUpdateConfirmation(Box<ProjectUpdatePlan>, bool, Box<RebaseConfirmation>),
    Stashes(Vec<crate::stash::Stash>),
    StashCreated(Option<crate::stash::Stash>, String),
    Shelves(Vec<crate::shelf::Shelf>),
    Shelved(crate::shelf::Shelf),
    StashFiles(String, Vec<PathBuf>),
    Conflicts(Vec<crate::conflict::Conflict>),
    MergeFile(Box<crate::conflict::MergeFile>),
    ConflictResolved(String),
    Navigation(
        crate::navigation::Menu,
        Vec<crate::navigation::RecentProject>,
        crate::branch_menu::Preferences,
        crate::favorites::Favorites,
        crate::branch_expansion::Expansion,
    ),
    ProjectDirectory(crate::navigation::Directory),
    ProjectFile(crate::editor_file::Loaded),
    ProjectSaved(Arc<crate::editor_file::Version>),
    EditorRefreshed(
        u64,
        Arc<crate::editor_file::Version>,
        Result<crate::editor_file::Update, GitError>,
    ),
    EditorReloaded(
        u64,
        Arc<crate::editor_file::Version>,
        Result<crate::editor_file::Loaded, GitError>,
    ),
    EditorConflictDiff(
        u64,
        u64,
        Result<
            (
                Option<crate::editor_file::Loaded>,
                crate::diff_scroll::Comparison,
            ),
            GitError,
        >,
    ),
    RepositoryCloned(PathBuf),
    RepositoryInitialized(PathBuf),
    DraftSaved,
    BranchDeleted(Box<crate::branch_delete::DeletedBranch>),
    BranchMerge(crate::branch_merge::Attempt),
    BranchRestored(
        Arc<crate::branch_delete::DeletedBranch>,
        crate::branch_delete::RestoreOutcome,
    ),
    Mutation {
        message: String,
        committed: bool,
        open_push: bool,
        warning: bool,
    },
}

pub struct Event {
    pub epoch: u64,
    pub result: Result<Response, GitError>,
    pub kind: Kind,
}

struct Job {
    epoch: u64,
    repo: Option<Repository>,
    request: Request,
}

pub struct Worker {
    tx: mpsc::SyncSender<Job>,
    latest: Arc<Mutex<[Epoch; KIND_COUNT]>>,
    progress: crate::progress::Hub,
}

struct Epoch {
    number: u64,
    cancellation: Cancellation,
}

impl Epoch {
    fn replace(&mut self, number: u64) {
        self.cancellation.cancel();
        self.number = number;
        self.cancellation = Cancellation::new();
    }
}

impl Worker {
    pub fn new() -> (Self, async_channel::Receiver<Event>) {
        let (tx, rx) = mpsc::sync_channel::<Job>(8);
        let (events, receiver) = async_channel::bounded(8);
        let latest = Arc::new(Mutex::new(std::array::from_fn(|_| Epoch {
            number: 0,
            cancellation: Cancellation::new(),
        })));
        let token = latest.clone();
        let progress = crate::progress::Hub::default();
        let reporter = progress.clone();
        thread::Builder::new()
            .name("git-worker".into())
            .spawn(move || {
                let mut history = None;
                let mut monitor = None;
                let mut push = None;
                let mut users = None;
                let mut graph_cache = crate::log_order::Cache::default();
                while let Ok(job) = rx.recv() {
                    let kind = job.request.kind();
                    let cancellation = {
                        let latest = token.lock().expect("request epochs");
                        if !job.request.mutating() && job.epoch != latest[kind as usize].number {
                            continue;
                        }
                        (!job.request.mutating())
                            .then(|| latest[kind as usize].cancellation.clone())
                    };
                    let task = job.request.progress().map(|(title, presentation)| {
                        reporter.start(job.epoch, &title, presentation, cancellation.clone())
                    });
                    let execute = || {
                        Self::execute(
                            job.repo,
                            job.request,
                            &mut history,
                            &mut monitor,
                            &mut push,
                            &mut users,
                            &mut graph_cache,
                        )
                    };
                    let execute = || {
                        if let Some(cancellation) = &cancellation {
                            cancellation.run(execute)
                        } else {
                            execute()
                        }
                    };
                    let result = if let Some(task) = &task {
                        task.run(execute)
                    } else {
                        execute()
                    };
                    let result = if task.as_ref().is_some_and(crate::progress::Task::cancelled) {
                        Ok(Response::Cancelled)
                    } else {
                        result
                    };
                    drop(task);
                    if events
                        .send_blocking(Event {
                            epoch: job.epoch,
                            result,
                            kind,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .expect("start Git worker");
        (
            Self {
                tx,
                latest,
                progress,
            },
            receiver,
        )
    }

    pub fn progress_listener(&self) -> crate::progress::Listener {
        self.progress.listen()
    }

    pub fn cancel_diff(&self, epoch: u64) {
        if let Ok(mut latest) = self.latest.lock() {
            latest[Kind::Diff as usize].replace(epoch);
        }
    }

    pub fn cancel_commit_preview(&self, epoch: u64) {
        if let Ok(mut latest) = self.latest.lock() {
            latest[Kind::CommitPreview as usize].replace(epoch);
        }
    }

    pub fn cancel_log_navigation(&self, epoch: u64) {
        if let Ok(mut latest) = self.latest.lock() {
            latest[Kind::LogNavigation as usize].replace(epoch);
        }
    }

    pub fn cancel_editor_conflict_diff(&self, epoch: u64) {
        if let Ok(mut latest) = self.latest.lock() {
            latest[Kind::EditorConflictDiff as usize].replace(epoch);
        }
    }

    pub fn submit(&self, epoch: u64, repo: Option<Repository>, request: Request) -> bool {
        let mut latest = self.latest.lock().expect("request epochs");
        let kind = request.kind();
        let opening = request.opens_repository();
        // Closing the URL form must cancel its read even when the work queue is full.
        if matches!(request, Request::CancelRemote) {
            latest[kind as usize].replace(epoch);
            return true;
        }
        if self
            .tx
            .try_send(Job {
                epoch,
                repo,
                request,
            })
            .is_err()
        {
            return false;
        }
        for (index, slot) in latest.iter_mut().enumerate() {
            if opening
                || kind == Kind::Mutation
                || kind == Kind::Snapshot && (index < 6 || index == Kind::LogNavigation as usize)
                || kind == Kind::PushPlan && (6..10).contains(&index)
                || matches!(kind, Kind::Selection | Kind::StashSelection)
                    && index == Kind::Diff as usize
                || kind == Kind::Stashes
                    && matches!(index, value if value == Kind::StashSelection as usize || value == Kind::Diff as usize)
                || index == kind as usize
            {
                slot.replace(epoch);
            }
        }
        true
    }

    fn execute(
        repo: Option<Repository>,
        request: Request,
        history: &mut Option<HistorySession>,
        monitor: &mut Option<Monitor>,
        push: &mut Option<PushSession>,
        users: &mut Option<Arc<crate::log_filter::Users>>,
        graph_cache: &mut crate::log_order::Cache,
    ) -> Result<Response, GitError> {
        if request.opens_repository() {
            let (repo_to_open, previous) = match request {
                Request::RestoreRecent => {
                    let Some(recent) =
                        Repository::recent_projects()?
                            .into_iter()
                            .find_map(|project| {
                                if !project.path.join(".git").exists() {
                                    return None;
                                }
                                Repository::open(&project.path).ok().filter(|repo| {
                                    crate::navigation::same_path(&repo.root, &project.path)
                                })
                            })
                    else {
                        return Ok(Response::NoRecentRepository);
                    };
                    (recent, None)
                }
                Request::Open(path) => (Repository::open(path)?, None),
                Request::OpenWithDraft(path, message) => (Repository::open(path)?, Some(message)),
                _ => unreachable!(),
            };
            if let (Some(repo), Some(message)) = (&repo, previous) {
                crate::draft::save(&repo.root, &message)
                    .map_err(|error| GitError(format!("Cannot save the commit draft: {error}")))?;
            }
            *push = None;
            *users = None;
            *graph_cache = crate::log_order::Cache::default();
            let repo = repo_to_open;
            let draft = crate::draft::load(&repo.root)
                .map_err(|error| GitError(format!("Cannot load the commit draft: {error}")))?;
            let watching = Monitor::new(&repo);
            let query = crate::log_filter::Filters::default();
            let (session, snapshot, page) = HistorySession::new(&repo, query, users, graph_cache)?;
            *history = Some(session);
            let listener = match watching {
                Ok((new_monitor, listener)) => {
                    *monitor = Some(new_monitor);
                    Ok(listener)
                }
                Err(error) => {
                    *monitor = None;
                    Err(error.to_string())
                }
            };
            if let Err(error) = repo.remember_project(&snapshot.branch) {
                crate::diagnostic!("RECENT_PROJECT save failed: {error}");
            }
            let order = changes::flat_order(&snapshot.changes);
            return Ok(Response::Snapshot(
                repo,
                snapshot,
                page,
                Some(listener),
                order,
                Some(draft),
                None,
            ));
        }
        if let Request::InitializeRepository(path) = request {
            return Ok(Response::RepositoryInitialized(
                Repository::initialize_empty_repository(&path)?,
            ));
        }
        if let Request::CloneRepository(url, path) = request {
            return Ok(Response::RepositoryCloned(Repository::clone_repository(
                &url, &path,
            )?));
        }
        if matches!(request, Request::Navigation(..)) && repo.is_none() {
            return Ok(Response::Navigation(
                crate::navigation::Menu {
                    references: Vec::new(),
                    has_remotes: false,
                    recent: Vec::new(),
                    previous: None,
                    current_tag: None,
                },
                Repository::recent_projects()?,
                crate::branch_menu::Preferences::default(),
                crate::favorites::Favorites::default(),
                crate::branch_expansion::Expansion::default(),
            ));
        }
        let repo = repo.ok_or_else(|| GitError("Open a repository first.".into()))?;
        let request = match request {
            Request::Search(text) => {
                let mut filters = history
                    .as_ref()
                    .map_or_else(crate::log_filter::Filters::default, |session| {
                        session.filters.clone()
                    });
                filters.text = text;
                Request::FilterLog(filters)
            }
            Request::PushChooseRemote(target, manual) => {
                Request::PushOpen(Some(repo.choose_push_remote(target, manual)?))
            }
            Request::PushChooseRemoteFromBranch(branch, target, manual) => {
                let target = repo.choose_push_remote_for_branch(target, manual, Some(&branch))?;
                Request::PushOpenBranch(branch, Some(target))
            }
            request => request,
        };
        Ok(match request {
            Request::LogPathDirectory(path, offset) => {
                Response::LogPathDirectory(repo.log_path_directory(&path, offset)?)
            }
            Request::LogUsers => {
                let loaded = repo.log_users(users.as_ref())?;
                *users = Some(loaded.clone());
                Response::LogUsers(loaded)
            }
            Request::DeletedHistory(deleted) => {
                let revisions = repo.deleted_branch_revisions(&deleted)?;
                let (commits, more) = repo.log_page_at(0, "", &revisions)?;
                let mut store = Store::new()?;
                let page = store.append(commits, more)?;
                *history = Some(HistorySession {
                    root: repo.root.clone(),
                    filters: crate::log_filter::Filters::default(),
                    prepared: None,
                    revisions,
                    store,
                });
                Response::HistoryReset(page, more, crate::log_filter::Filters::default())
            }
            request @ (Request::Refresh | Request::RefreshAtCommit(_)) => {
                let query = history
                    .as_ref()
                    .map_or_else(crate::log_filter::Filters::default, |h| h.filters.clone());
                let (mut session, snapshot, page) =
                    HistorySession::new(&repo, query, users, graph_cache)?;
                let focus = if let Request::RefreshAtCommit(id) = request {
                    match session.locate_commit(&repo, &page, &id) {
                        Ok(focus) => focus,
                        Err(error) => {
                            if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                                crate::diagnostic!("LOG_FOCUS id={id} error={error}");
                            }
                            None
                        }
                    }
                } else {
                    None
                };
                *history = Some(session);
                let order = changes::flat_order(&snapshot.changes);
                Response::Snapshot(repo, snapshot, page, None, order, None, focus)
            }
            Request::Status => {
                let changes = repo.working_changes()?;
                let order = changes::flat_order(&changes);
                Response::Status(changes, order)
            }
            Request::More(offset) => {
                let session = history
                    .as_mut()
                    .ok_or_else(|| GitError("Open a repository first.".into()))?;
                session.require_repository(&repo)?;
                let page = session.load_page(&repo, offset)?;
                Response::History(vec![page], session.store.loaded, session.store.has_more)
            }
            Request::HistoryPages(offsets) => {
                let session = history
                    .as_mut()
                    .ok_or_else(|| GitError("Open a repository first.".into()))?;
                session.require_repository(&repo)?;
                if offsets.len() > 3 {
                    return Err(GitError("Too many history pages requested.".into()));
                }
                let pages = offsets
                    .into_iter()
                    .map(|offset| session.store.read(offset))
                    .collect::<Result<Vec<_>, _>>()?;
                Response::History(pages, session.store.loaded, session.store.has_more)
            }
            Request::LogRelatives { row, id, parent } => {
                let session = history
                    .as_mut()
                    .ok_or_else(|| GitError("Open commit history first.".into()))?;
                session.require_repository(&repo)?;
                Response::LogRelatives(session.relatives(&repo, row, &id, parent)?)
            }
            Request::LogJump { row, id } => {
                let session = history
                    .as_mut()
                    .ok_or_else(|| GitError("Open commit history first.".into()))?;
                session.require_repository(&repo)?;
                let offset = row / crate::git::LOG_PAGE_SIZE * crate::git::LOG_PAGE_SIZE;
                while session.store.loaded < offset && session.store.has_more {
                    session.load_page(&repo, session.store.loaded)?;
                }
                let page = session.load_page(&repo, offset)?;
                if !page
                    .commits
                    .get(row - offset)
                    .is_some_and(|commit| commit.id == id)
                {
                    return Err(GitError(
                        "The selected commit moved. Try the action again.".into(),
                    ));
                }
                Response::LogJump(page, session.store.loaded, session.store.has_more)
            }
            Request::FilterLog(query) => {
                let (session, snapshot, page) =
                    HistorySession::new(&repo, query.clone(), users, graph_cache)?;
                *history = Some(session);
                Response::HistoryReset(page, snapshot.has_more, query)
            }
            Request::CommitFiles(id) => Response::Files(repo.commit_file_statuses(&id)?),
            Request::SelectedCommitChanges(ranges) => {
                let session = history
                    .as_mut()
                    .ok_or_else(|| GitError("Open commit history first.".into()))?;
                session.require_repository(&repo)?;
                let mut end = 0;
                for range in &ranges {
                    if range.start < end
                        || range.start >= range.end
                        || range.end > session.store.loaded
                    {
                        return Err(GitError("The selected commit range is invalid.".into()));
                    }
                    end = range.end;
                }
                let mut composer = crate::commit_selection::Composer::default();
                let mut page: Option<Arc<Page>> = None;
                let mut ids = Vec::with_capacity(crate::git::LOG_PAGE_SIZE);
                for range in ranges.into_iter().rev() {
                    for index in range.rev() {
                        let offset = index / crate::git::LOG_PAGE_SIZE * crate::git::LOG_PAGE_SIZE;
                        if page.as_ref().is_none_or(|page| page.offset != offset) {
                            page = Some(session.store.read(offset)?);
                        }
                        ids.push(
                            page.as_ref().expect("selected history page").commits[index - offset]
                                .id
                                .clone(),
                        );
                        if ids.len() == crate::git::LOG_PAGE_SIZE {
                            repo.append_selected_changes(&mut composer, &ids)?;
                            ids.clear();
                        }
                    }
                }
                repo.append_selected_changes(&mut composer, &ids)?;
                Response::SelectedChanges(composer.finish())
            }
            Request::SelectedChangeDiff(change) => {
                if let Some(document) = repo.selected_image_diff(&change) {
                    return Ok(Response::Diff(document));
                }
                let diff = repo.selected_change_diff(&change)?;
                Response::Diff(Document::parse(diff.text, diff.truncated))
            }
            Request::CompareWorkingTree(branch) => {
                let comparison = repo.compare_working_tree(&branch)?;
                let preferences =
                    crate::branch_compare::Preferences::load(&repo.root).map_err(|error| {
                        GitError(format!("Cannot load the comparison preferences: {error}"))
                    })?;
                let tree = crate::branch_compare::ComparisonTree::new(
                    &comparison.changes,
                    preferences.swapped,
                );
                Response::WorkingComparison(comparison, preferences, tree)
            }
            Request::ComparisonDiff(plan, change, swapped, previous) => {
                if let Some((document, stamp)) =
                    repo.comparison_image_preview(&plan, &change, swapped)?
                {
                    return Ok(Response::ComparisonDiff(
                        (previous != Some(stamp)).then_some(document),
                        stamp,
                    ));
                }
                let preview = repo.comparison_preview(&plan, &change, swapped, previous)?;
                Response::ComparisonDiff(
                    preview
                        .diff
                        .map(|diff| Document::parse(diff.text, diff.truncated)),
                    preview.stamp,
                )
            }
            Request::PrepareComparisonGet(plan, changes) => Response::ComparisonGetPrepared(
                Box::new(repo.prepare_comparison_get(&plan, &changes)?),
            ),
            Request::ApplyComparisonGet(prepared, overwrite) => {
                let applied = repo.apply_comparison_get(&prepared, overwrite);
                let refreshed = repo.compare_working_tree(prepared.branch());
                let error = match &applied {
                    Err(error) => Some(error.to_string()),
                    Ok(()) => refreshed.as_ref().err().map(|error| {
                        format!(
                            "The files were copied, but the comparison could not refresh: {error}"
                        )
                    }),
                };
                Response::ComparisonGetFinished(refreshed.ok(), error)
            }
            Request::Navigation(branch, supplied) => {
                if let Err(error) = repo.update_recent_branch(&branch) {
                    crate::diagnostic!("RECENT_PROJECT branch update failed: {error}");
                }
                let preferences =
                    supplied.unwrap_or_else(|| crate::branch_menu::Preferences::load(&repo.root));
                Response::Navigation(
                    repo.navigation_menu(&preferences)?,
                    Repository::recent_projects()?,
                    preferences,
                    crate::favorites::Favorites::load(&repo.root).unwrap_or_default(),
                    crate::branch_expansion::Expansion::load(&repo.root).unwrap_or_default(),
                )
            }
            Request::ProjectDirectory(path, offset) => {
                Response::ProjectDirectory(repo.project_directory(&path, offset)?)
            }
            Request::ProjectFile(path) => Response::ProjectFile(repo.editor_file(&path)?),
            Request::RefreshEditor(id, version) => {
                let update = repo.refresh_editor_file(&version);
                Response::EditorRefreshed(id, version, update)
            }
            Request::ReloadEditor(id, version) => {
                let file = repo.editor_file(&version.path);
                Response::EditorReloaded(id, version, file)
            }
            Request::EditorConflictDiff(id, path, memory, revision) => {
                let document = repo.editor_file(&path).and_then(|disk| {
                    repo.compare_editor_texts(&disk.text, &memory)
                        .map(|comparison| (Some(disk), comparison))
                });
                Response::EditorConflictDiff(id, revision, document)
            }
            Request::RefreshEditorConflictDiff(id, disk, memory, revision) => {
                let document = repo
                    .compare_editor_texts(&disk, &memory)
                    .map(|comparison| (None, comparison));
                Response::EditorConflictDiff(id, revision, document)
            }
            Request::SaveProjectFile(version, text) => {
                Response::ProjectSaved(Arc::new(repo.save_editor_file(&version, &text).map_err(
                    |error| GitError(format!("Cannot save {}: {error}", version.path.display())),
                )?))
            }
            Request::SaveDraft {
                message,
                revision,
                current,
            } => {
                crate::draft::save_if_current(&repo.root, &message, revision, &current)
                    .map_err(|error| GitError(format!("Cannot save the commit draft: {error}")))?;
                Response::DraftSaved
            }
            Request::CheckoutBranch(branch) => {
                Self::navigate(&repo, || repo.checkout_branch(&branch))?
            }
            Request::MergeBranch(branch, current) => {
                Response::BranchMerge(repo.merge_branch(&branch, &current)?)
            }
            Request::SmartMerge(smart) => Response::BranchMerge(
                crate::branch_merge::Attempt::Complete(repo.smart_merge_branch(&smart)?),
            ),
            Request::FinishBranchMerge(continuation) => Response::BranchMerge(
                crate::branch_merge::Attempt::Complete(repo.finish_branch_merge(&continuation)?),
            ),
            Request::RenameBranch(branch, name, unset_upstream) => {
                let result = repo.rename_branch(&branch, &name, unset_upstream)?;
                Response::Mutation {
                    message: result.message,
                    committed: false,
                    open_push: false,
                    warning: result.warning,
                }
            }
            Request::DeleteBranch(branch) => {
                Response::BranchDeleted(Box::new(repo.delete_local_branch(&branch)?))
            }
            Request::DeleteTrackedBranch(deleted) => {
                Self::pushed(repo.delete_tracked_branch(&deleted)?)
            }
            Request::DeleteRemoteBranch(branch) => {
                Self::pushed(repo.delete_remote_branch(&branch)?)
            }
            Request::UpdateBranch(branch) => Self::pushed(repo.update_branch(&branch)?),
            Request::RestoreBranch(deleted) => {
                let outcome = repo.restore_deleted_branch(&deleted)?;
                Response::BranchRestored(deleted, outcome)
            }
            Request::NewBranch(name, checkout, start) => {
                if checkout {
                    Self::navigate(&repo, || {
                        repo.new_branch_from(&name, checkout, start.as_deref())
                    })?
                } else {
                    Self::pushed(repo.new_branch_from(&name, false, start.as_deref())?)
                }
            }
            Request::CommitPatch(id, path) => {
                repo.export_commit_patch(&id, &path)?;
                Response::CommitPatch(format!("Created patch {}.", path.display()))
            }
            Request::PrepareCommitOperation(operation, id, branch) => {
                Response::CommitOperationPrepared(
                    repo.prepare_commit_operation(operation, &id, &branch)?,
                )
            }
            Request::ApplyCommitOperation(prepared) => {
                if prepared.root != repo.root {
                    return Err(GitError(
                        "The repository changed. Open the commit menu again.".into(),
                    ));
                }
                Self::pushed(repo.apply_commit_operation(
                    prepared.operation,
                    &prepared.id,
                    &prepared.head,
                    &prepared.branch,
                )?)
            }
            Request::HistoryEditAvailability(id) => {
                let availability = repo.history_edit_availability(&id)?;
                Response::HistoryEditAvailability(id, availability)
            }
            Request::PrepareHistoryEdit(kind, id, branch) => Response::HistoryEditPrepared(
                Box::new(repo.prepare_history_edit(kind, &id, &branch)?),
            ),
            Request::ApplyHistoryEdit(plan, message) => Response::HistoryEditApplied(
                repo.apply_history_edit(Arc::unwrap_or_clone(plan), message)?,
            ),
            Request::NewCommitTag(name, id) => Self::pushed(repo.new_commit_tag(&name, &id)?),
            Request::CheckoutRevision(revision) => {
                Self::navigate(&repo, || repo.checkout_revision(&revision))?
            }
            Request::NewWorktree(path, branch) => Self::pushed(repo.new_worktree(&path, &branch)?),
            Request::CloneRepository(..) | Request::InitializeRepository(_) => unreachable!(),
            Request::Conflicts => Response::Conflicts(repo.conflicts()?),
            Request::MergeFile(conflict) => {
                Response::MergeFile(Box::new(repo.load_merge_file(&conflict)?))
            }
            Request::AcceptConflict(conflict, side) => {
                Response::ConflictResolved(repo.accept_conflict(&conflict, side)?)
            }
            Request::SaveMergeFile(file, result) => {
                Response::ConflictResolved(repo.save_merge_file(&file, &result)?)
            }
            Request::WorkingDiff(change) => Response::WorkingPreview(Box::new(
                crate::working_diff::Preview::load(&repo, &change)?,
            )),
            Request::DeleteWorkingFiles(changes) => {
                Response::WorkingFilesDeleted(repo.delete_working_files(&changes)?)
            }
            Request::ApplyWorkingBlock(version, head, text) => {
                repo.apply_working_block(&version, &head, &text)?;
                Response::WorkingBlockApplied
            }
            Request::CopyPaths(paths) => {
                Response::CopyPaths(crate::copy_path::Paths::prepare(&repo.root, paths)?)
            }
            Request::PrepareRollback(changes) => {
                Response::RollbackPrepared(Box::new(repo.prepare_rollback(&changes)?))
            }
            Request::ApplyRollback(prepared, included, delete_added) => {
                repo.apply_rollback(&prepared, &included, delete_added)?;
                Response::RollbackFinished
            }
            Request::AddToVcs(changes) => {
                let current = repo.changes()?;
                let current: std::collections::BTreeMap<_, _> = current
                    .iter()
                    .map(|change| (&change.path, change))
                    .collect();
                if changes.is_empty()
                    || changes
                        .iter()
                        .any(|change| current.get(&change.path).copied() != Some(change))
                {
                    return Err(GitError(
                        "The selected changes changed. Refresh Changes and try Add to VCS again."
                            .into(),
                    ));
                }
                let paths: Vec<_> = changes.iter().map(|change| change.path.clone()).collect();
                for path in &paths {
                    repo.get_path(path, &[])?;
                }
                repo.stage(&paths)?;
                Response::Mutation {
                    message: "Files added to Git".into(),
                    committed: false,
                    open_push: false,
                    warning: false,
                }
            }
            Request::CommitDiff(id, path) => {
                if let Some(document) = repo.commit_image_diff(&id, &path)? {
                    return Ok(Response::CommitPreview(document));
                }
                let diff = repo.commit_diff(&id, &path)?;
                Response::CommitPreview(Document::parse(diff.text, diff.truncated))
            }
            Request::RevisionDiff(path, entry) => {
                use crate::image_diff::{Images, Source};
                if entry.kind == crate::revision_browser::Kind::File
                    && crate::image_diff::supports(&path)
                    && let Some(document) = Images::document(
                        &repo,
                        [
                            Some(Source::Blob {
                                path: path.clone(),
                                oid: entry.oid.clone(),
                            }),
                            Some(Source::Working(path.clone())),
                        ],
                    )
                {
                    return Ok(Response::CommitPreview(document));
                }
                let diff = repo.revision_diff_with_local(&path, &entry)?;
                Response::CommitPreview(Document::parse(diff.text, diff.truncated))
            }
            Request::Commit {
                paths,
                message,
                amend,
                push,
                confirmed_exclusions,
            } => {
                let excluded = repo.merge_exclusions(&paths)?;
                if !excluded.is_empty() && confirmed_exclusions.as_ref() != Some(&excluded) {
                    return Ok(Response::MergeExcluded {
                        retry: Box::new(Request::Commit {
                            paths,
                            message,
                            amend,
                            push,
                            confirmed_exclusions: Some(excluded.clone()),
                        }),
                        excluded,
                    });
                }
                let result =
                    repo.commit_selected_with_exclusions(&paths, &message, amend, &excluded)?;
                Response::Mutation {
                    message: result,
                    committed: true,
                    open_push: push,
                    warning: false,
                }
            }
            Request::Sync(operation) => Response::Mutation {
                message: repo.synchronize(operation)?,
                committed: false,
                open_push: false,
                warning: false,
            },
            Request::LoadProjectUpdate => Response::ProjectUpdatePrompt(
                repo.project_update_plan()?.map(Box::new),
                PushPreferences::load(&repo.root),
            ),
            Request::UpdateProject(plan, operation) => {
                if let ProjectUpdate::Update {
                    method,
                    skip_dialog,
                    approval: None,
                } = &operation
                {
                    PushPreferences::save_project_update(&repo.root, *method, *skip_dialog)?;
                }
                match repo.update_project(&plan, &operation)? {
                    ProjectUpdateOutcome::Complete(message) => Self::pushed(message),
                    ProjectUpdateOutcome::Confirm(confirmation) => {
                        let ProjectUpdate::Update { skip_dialog, .. } = operation else {
                            unreachable!("only rebase requires confirmation");
                        };
                        Response::ProjectUpdateConfirmation(plan, skip_dialog, confirmation)
                    }
                }
            }
            request @ (Request::PushOpen(_)
            | Request::PushOpenBranch(..)
            | Request::PushOpenRevision(_)
            | Request::PushRetargetRevision { .. }) => {
                *push = None;
                let plan = match request {
                    Request::PushOpen(target) => repo.push_plan(target)?,
                    Request::PushOpenBranch(branch, target) => {
                        repo.push_plan_for_branch(&branch, target)?
                    }
                    Request::PushOpenRevision(id) => repo.push_plan_for_revision(&id)?,
                    Request::PushRetargetRevision {
                        source,
                        target,
                        choose_remote_mapping,
                    } => repo.retarget_revision_push(source, target, choose_remote_mapping)?,
                    _ => unreachable!(),
                };
                let (commits, more) = repo.push_page(&plan, 0)?;
                let mut store = Store::new()?;
                let page = store.append(commits, more)?;
                *push = Some(PushSession {
                    root: repo.root.clone(),
                    plan: plan.clone(),
                    store,
                });
                Response::PushPlan(plan, page, more, PushPreferences::load(&repo.root))
            }
            Request::PushPages(offsets) => {
                let session = push
                    .as_mut()
                    .ok_or_else(|| GitError("Open Push first.".into()))?;
                session.require_repository(&repo)?;
                if offsets.len() > 3 {
                    return Err(GitError("Too many outgoing pages requested.".into()));
                }
                let mut pages = Vec::with_capacity(offsets.len());
                for offset in offsets {
                    let page = if offset < session.store.loaded {
                        session.store.read(offset)?
                    } else if offset == session.store.loaded && session.store.has_more {
                        let (commits, more) = repo.push_page(&session.plan, offset)?;
                        session.store.append(commits, more)?
                    } else {
                        return Err(GitError("The outgoing history page is not loaded.".into()));
                    };
                    pages.push(page);
                }
                Response::PushHistory(pages, session.store.loaded, session.store.has_more)
            }
            Request::PushFiles(id) => {
                let session = push
                    .as_ref()
                    .ok_or_else(|| GitError("Open Push first.".into()))?;
                session.require_repository(&repo)?;
                Response::PushFiles(match id {
                    Some(id) => repo.commit_changes(&id)?,
                    None => repo.push_changes(&session.plan)?,
                })
            }
            Request::ClosePush => {
                *push = None;
                Response::PushClosed
            }
            Request::Push {
                plan,
                options,
                remember_force,
            } => {
                *push = None;
                if options.force
                    && remember_force
                    && let Some(target) = &plan.target
                    && let Err(error) = PushPreferences::remember(&repo.root, target)
                {
                    crate::diagnostic!("Cannot save Push preferences: {error}");
                }
                let preferences = PushPreferences::load(&repo.root);
                match repo.push_attempt(&plan, options)? {
                    PushAttempt::Complete(message) => Self::pushed(message),
                    PushAttempt::Rejected(mut rejected) => {
                        rejected.preferred =
                            preferences.update_method.unwrap_or(rejected.preferred);
                        if preferences.auto_update {
                            let method = rejected.preferred;
                            Self::recover_push(
                                &repo,
                                Box::new(PushRecovery::new(rejected, method, false)),
                            )?
                        } else {
                            Response::PushRejected(rejected)
                        }
                    }
                }
            }
            Request::RecoverPush {
                rejected,
                method,
                remember,
            } => {
                if let Err(error) = PushPreferences::save_update(&repo.root, method, remember) {
                    crate::diagnostic!("Cannot save Push preferences: {error}");
                }
                let merge_acknowledged = rejected.merge_commits && method == UpdateMethod::Rebase;
                Self::recover_push(
                    &repo,
                    Box::new(PushRecovery::new(rejected, method, merge_acknowledged)),
                )?
            }
            Request::ResumePush(recovery) => Self::recover_push(&repo, recovery)?,
            Request::CheckRemote { url } => {
                repo.check_remote_url(&url)?;
                Response::RemoteChecked
            }
            Request::Stashes => Response::Stashes(repo.stashes()?),
            Request::CreateStash(options, expected_branch) => {
                if repo.current_branch()?.unwrap_or_else(|| "HEAD".into()) != expected_branch {
                    return Err(GitError(
                        "The current branch changed. Open Stash again before saving changes."
                            .into(),
                    ));
                }
                let (created, message) = repo.create_stash(&options)?;
                Response::StashCreated(created, message)
            }
            Request::RemoveStashes(removal) => Self::pushed(repo.remove_stashes(&removal)?),
            Request::Shelves => Response::Shelves(repo.shelves()?),
            Request::Shelve {
                changes,
                message,
                expected_branch,
            } => {
                if repo.current_branch()?.unwrap_or_else(|| "HEAD".into()) != expected_branch {
                    return Err(GitError(
                        "The current branch changed. Review the changes before shelving.".into(),
                    ));
                }
                Response::Shelved(repo.shelve_changes(&changes, &message)?)
            }
            Request::ApplyShelf(shelf, remove, expected_branch) => {
                if repo.current_branch()?.unwrap_or_else(|| "HEAD".into()) != expected_branch {
                    return Err(GitError(
                        "The current branch changed. Open Shelf again before unshelving.".into(),
                    ));
                }
                Self::pushed(repo.apply_shelf(&shelf, remove)?)
            }
            Request::DeleteShelf(shelf) => {
                repo.delete_shelf(&shelf)?;
                Self::pushed("Deleted from Shelf.".into())
            }
            Request::RestoreShelf(shelf) => {
                repo.restore_shelf(&shelf)?;
                Self::pushed("Shelf restored.".into())
            }
            Request::RenameShelf(shelf, name) => {
                repo.rename_shelf(&shelf, &name)?;
                Self::pushed("Shelf renamed.".into())
            }
            Request::StashFiles(id) => {
                let files = repo.stash_files(&id)?;
                Response::StashFiles(id, files)
            }
            Request::StashDiff(id, path) => {
                let (diff, revision) = repo.stash_diff_revision(&id, &path)?;
                if let Some(document) = repo.commit_image_diff(&revision, &path)? {
                    return Ok(Response::Diff(document));
                }
                Response::Diff(Document::parse(diff.text, diff.truncated))
            }
            Request::RestoreStash {
                id,
                entry,
                pop,
                reinstate_index,
                finish,
                branch,
                expected_branch,
            } => {
                if entry.as_ref().is_some_and(|entry| entry.id != id) {
                    return Err(GitError(
                        "The selected stash identity is inconsistent. Refresh Stashes.".into(),
                    ));
                }
                let actual = repo.current_branch()?.unwrap_or_else(|| "HEAD".into());
                if actual != expected_branch {
                    return Err(GitError(
                        "The current branch changed. Open Stashes again before restoring.".into(),
                    ));
                }
                Self::pushed(if let Some(branch) = branch {
                    if let Some(entry) = entry {
                        repo.branch_from_stash_entry(&entry, &branch)?
                    } else {
                        repo.branch_from_stash(&id, &branch)?
                    }
                } else if finish {
                    repo.finish_stash_restore(&id, pop)?
                } else if let Some(entry) = entry {
                    repo.restore_stash_entry(&entry, pop, reinstate_index)?
                } else {
                    repo.restore_stash(&id, pop, reinstate_index)?
                })
            }
            Request::LoadPreferences => Response::Preferences(PushPreferences::load(&repo.root)),
            Request::SavePreferences { method, automatic } => {
                PushPreferences::save_update(&repo.root, method, automatic)?;
                Response::Preferences(PushPreferences::load(&repo.root))
            }
            Request::AddRemote { name, url, fetch } => {
                repo.add_remote(&name, &url)?;
                let warning = if fetch {
                    repo.fetch_remote(&name)
                        .err()
                        .map(|error| error.to_string())
                } else {
                    None
                };
                Response::RemoteAdded(warning)
            }
            Request::CancelRemote => Response::RemoteCancelled,
            Request::PushChooseRemote(..) | Request::PushChooseRemoteFromBranch(..) => {
                unreachable!()
            }
            Request::RestoreRecent
            | Request::Open(_)
            | Request::OpenWithDraft(..)
            | Request::Search(_) => unreachable!(),
        })
    }

    fn navigate(
        repo: &Repository,
        operation: impl FnOnce() -> Result<String, GitError>,
    ) -> Result<Response, GitError> {
        let previous = repo.current_branch()?;
        let mut message = operation()?;
        if let Some(previous) = previous
            && let Err(error) = crate::recent_branches::Previous::save(&repo.root, &previous)
        {
            message.push_str(&format!("\nCannot save the previous branch: {error}"));
        }
        Ok(Self::pushed(message))
    }

    fn pushed(message: String) -> Response {
        Response::Mutation {
            message,
            committed: false,
            open_push: false,
            warning: false,
        }
    }

    fn recover_push(
        repo: &Repository,
        mut recovery: Box<PushRecovery>,
    ) -> Result<Response, GitError> {
        // Rebased performs at most ten push attempts, including the initial push.
        while recovery.attempts < 10 {
            let plan = match repo.update_rejected_push(&recovery)? {
                UpdateResult::Updated(plan) => plan,
                UpdateResult::Confirmation(confirmation) => {
                    return Ok(Response::RebaseConfirmation(
                        recovery,
                        Box::new(confirmation),
                    ));
                }
            };
            recovery.attempts += 1;
            match repo.push_attempt(&plan, recovery.rejected.options)? {
                PushAttempt::Complete(message) => return Ok(Self::pushed(message)),
                PushAttempt::Rejected(next) => recovery.rejected_again(next),
            }
        }
        Err(GitError(format!(
            "Push remained rejected after ten attempts.\n{}",
            recovery.rejected.message
        )))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Ok(latest) = self.latest.lock() {
            for slot in latest.iter() {
                slot.cancellation.cancel();
            }
        }
    }
}

struct PushSession {
    root: PathBuf,
    plan: PushPlan,
    store: Store,
}

impl PushSession {
    fn require_repository(&self, repo: &Repository) -> Result<(), GitError> {
        if self.root == repo.root {
            Ok(())
        } else {
            Err(GitError("The repository changed. Open Push again.".into()))
        }
    }
}

pub struct HistoryFocus {
    pub row: usize,
    pub page: Arc<Page>,
    pub loaded: usize,
    pub has_more: bool,
}

struct HistorySession {
    root: PathBuf,
    filters: crate::log_filter::Filters,
    prepared: Option<crate::log_filter::Prepared>,
    revisions: Vec<String>,
    store: Store,
}

impl HistorySession {
    fn locate_commit(
        &mut self,
        repo: &Repository,
        first: &Arc<Page>,
        id: &str,
    ) -> Result<Option<HistoryFocus>, GitError> {
        let (row, page) = if let Some(row) = first.commits.iter().position(|commit| commit.id == id)
        {
            (row, first.clone())
        } else {
            if !self.store.has_more {
                return Ok(None);
            }
            let prepared = self.prepared.as_ref().expect("refreshed log");
            let Some(row) = prepared.row_of(repo, id)? else {
                return Ok(None);
            };
            let target = row / crate::git::LOG_PAGE_SIZE * crate::git::LOG_PAGE_SIZE;
            while self.store.loaded < target {
                self.load_page(repo, self.store.loaded)?;
            }
            let page = self.load_page(repo, target)?;
            if page
                .commits
                .get(row - target)
                .is_none_or(|commit| commit.id != id)
            {
                return Err(GitError(
                    "The history page changed. Refresh the log.".into(),
                ));
            }
            (row, page)
        };
        Ok(Some(HistoryFocus {
            row,
            page,
            loaded: self.store.loaded,
            has_more: self.store.has_more,
        }))
    }
    fn load_page(&mut self, repo: &Repository, offset: usize) -> Result<Arc<Page>, GitError> {
        if offset < self.store.loaded {
            return self.store.read(offset);
        }
        if offset != self.store.loaded || !self.store.has_more {
            return Err(GitError("The history page is not loaded.".into()));
        }
        if let Some(prepared) = &self.prepared {
            let page = prepared.history_page(repo, offset)?;
            self.store
                .append_projected(page.commits, page.more, page.parents.as_deref())
        } else {
            let (commits, more) = repo.log_page_at(offset, "", &self.revisions)?;
            self.store.append(commits, more)
        }
    }

    fn relatives(
        &mut self,
        repo: &Repository,
        row: usize,
        id: &str,
        parent: bool,
    ) -> Result<Vec<Relative>, GitError> {
        let has_order = self
            .prepared
            .as_ref()
            .map(|prepared| prepared.has_order())
            .transpose()?
            .unwrap_or(false);
        let cached = if has_order {
            None
        } else {
            self.store.direct_relatives(row, id, parent)?
        };
        let mut rows = if let Some(rows) = cached {
            rows
        } else if let Some(prepared) = &self.prepared {
            prepared.relatives(repo, row, id, parent)?
        } else {
            let tips = self.revisions.join("\n") + "\n";
            crate::log_order::Order::linear(repo, tips.as_bytes())?.relatives(row, id, parent)?
        };
        if rows.len() > 1 {
            let details_limit = rows.len().min(128);
            let mut ids = String::new();
            for related in &rows[..details_limit] {
                ids.push_str(&related.id);
                ids.push('\n');
            }
            // Reference popups display the hash when commit details are unavailable.
            if let Ok(details) = crate::log_filter::read_commit_details(repo, &ids) {
                for (row, commit) in rows.iter_mut().zip(details) {
                    if row.id == commit.id {
                        row.description = Some(commit);
                    }
                }
            }
        }
        Ok(rows)
    }

    fn new(
        repo: &Repository,
        filters: crate::log_filter::Filters,
        users: &mut Option<Arc<crate::log_filter::Users>>,
        graph_cache: &crate::log_order::Cache,
    ) -> Result<(Self, Snapshot, Arc<Page>), GitError> {
        let prepared = repo.prepare_log_cached(filters.clone(), users, graph_cache)?;
        let revisions = Vec::new();
        let history_page = prepared.history_page(repo, 0)?;
        let mut snapshot = repo.snapshot_matching("", &[])?;
        snapshot.commits = history_page.commits;
        snapshot.has_more = history_page.more;
        let mut store = Store::new()?;
        let page = store.append_projected(
            std::mem::take(&mut snapshot.commits),
            snapshot.has_more,
            history_page.parents.as_deref(),
        )?;
        Ok((
            Self {
                root: repo.root.clone(),
                filters,
                prepared: Some(prepared),
                revisions,
                store,
            },
            snapshot,
            page,
        ))
    }
    fn require_repository(&self, repo: &Repository) -> Result<(), GitError> {
        if self.root == repo.root {
            Ok(())
        } else {
            Err(GitError("The repository changed. Refresh the log.".into()))
        }
    }
}
