use crate::{
    input::Editor,
    merge_ui::MergeExcluded,
    progress_ui::Progress,
    push_ui::PushDialog,
    rebase_ui::RebaseDialog,
    rejected_ui::PushRejected,
    unstash_ui::UnstashDialog,
    worker::{Event, KIND_COUNT, Kind, Request, Response, Worker},
};
use gpui::{prelude::*, *};
use rustgit_client::{
    changes::{Key as ChangeKey, Selection as ChangeSelection},
    git::{Commit, CommitFile, LOG_PAGE_SIZE, Repository, Snapshot, SyncOperation},
    graph::{GraphRow, reference_color},
    history::{Cache as HistoryCache, Page as HistoryPage},
    keywords::Language,
    push::UpdateMethod,
    references,
    settings::PushPreferences,
    tree::{Row as FileRow, rows as file_tree},
    watch,
};
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const CHROME: u32 = 0x26282c;
const PANEL: u32 = 0x191a1c;
const BORDER: u32 = 0x2b2d31;
const TEXT: u32 = 0xb5b7bd;
const MUTED: u32 = 0x73767c;
const BLUE: u32 = 0x71a1fe;
const SELECTED: u32 = 0x2a4371;
const ROW: f32 = 26.;
const WATCH_REFRESH_INTERVAL: Duration = Duration::from_secs(3);
const WATCH_WINDOW_RESTORE: u8 = 8;

#[path = "conflict_ui.rs"]
mod conflict_ui;
#[path = "saved_dialog.rs"]
mod saved_dialog;
#[path = "stash_view.rs"]
mod stash_view;
use conflict_ui::ConflictDialog;
#[path = "project_update_ui.rs"]
mod project_update_ui;
use project_update_ui::UpdateDialog;
#[path = "navigation_ui.rs"]
mod navigation_ui;
use navigation_ui::Navigation;
#[path = "deleted_ui.rs"]
mod deleted_ui;
use deleted_ui::DeletedReview;
#[path = "smart_merge_ui.rs"]
mod smart_merge_ui;
use smart_merge_ui::SmartMergeDialog;
#[path = "branch_compare_ui.rs"]
mod branch_compare_ui;
use branch_compare_ui::WorkingComparison;
#[path = "branch_get_ui.rs"]
mod branch_get_ui;
use branch_get_ui::GetDialog;
#[path = "log_filter_ui.rs"]
mod log_filter_ui;
use log_filter_ui::LogFilters;
#[path = "log_period_ui.rs"]
mod log_period_ui;
use log_period_ui::LogPeriod;
#[path = "log_paths_ui.rs"]
mod log_paths_ui;
use log_paths_ui::LogPaths;
#[path = "changes_tree_ui.rs"]
mod changes_tree_ui;
#[path = "changes_ui.rs"]
mod changes_ui;
#[path = "commit_context_ui.rs"]
mod commit_context_ui;
#[path = "copy_path_ui.rs"]
mod copy_path_ui;
#[path = "editor_ui.rs"]
mod editor_ui;
#[path = "file_conflict_ui.rs"]
mod file_conflict_ui;
#[path = "image_preview_ui.rs"]
pub(crate) mod image_preview_ui;
#[path = "markdown_ui.rs"]
mod markdown_ui;
#[path = "project_search_ui.rs"]
mod project_search_ui;
#[path = "revision_browser_ui.rs"]
mod revision_browser_ui;
#[path = "rollback_ui.rs"]
mod rollback_ui;

actions!(
    client,
    [
        Open,
        Refresh,
        CommitAction,
        FocusChanges,
        PushAction,
        PullAction,
        FetchAction,
        CloseDiff,
        NextCommit,
        PreviousCommit,
        NextChange,
        PreviousChange,
        ExtendNextChange,
        ExtendPreviousChange,
        FirstChange,
        LastChange,
        SelectAllChanges,
        ToggleInclusion,
        ShowWorkingDiff,
        CollapseChanges,
        ExpandChanges
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-o", Open, None),
        KeyBinding::new("ctrl-alt-y", Refresh, None),
        KeyBinding::new("ctrl-k", CommitAction, None),
        KeyBinding::new("alt-0", FocusChanges, Some("GitClient")),
        KeyBinding::new("ctrl-shift-k", PushAction, None),
        KeyBinding::new("ctrl-t", PullAction, None),
        KeyBinding::new("escape", CloseDiff, Some("!FileFind && !ProjectFind")),
        KeyBinding::new("down", NextCommit, Some("GitClient")),
        KeyBinding::new("up", PreviousCommit, Some("GitClient")),
        KeyBinding::new("down", NextChange, Some("ChangesTree")),
        KeyBinding::new("up", PreviousChange, Some("ChangesTree")),
        KeyBinding::new("shift-down", ExtendNextChange, Some("ChangesTree")),
        KeyBinding::new("shift-up", ExtendPreviousChange, Some("ChangesTree")),
        KeyBinding::new("home", FirstChange, Some("ChangesTree")),
        KeyBinding::new("end", LastChange, Some("ChangesTree")),
        KeyBinding::new("ctrl-a", SelectAllChanges, Some("ChangesTree")),
        KeyBinding::new("space", ToggleInclusion, Some("ChangesTree")),
        KeyBinding::new("enter", ShowWorkingDiff, Some("ChangesTree")),
        KeyBinding::new("ctrl-d", ShowWorkingDiff, Some("ChangesTree")),
        KeyBinding::new("left", CollapseChanges, Some("ChangesTree")),
        KeyBinding::new("right", ExpandChanges, Some("ChangesTree")),
    ]);
    stash_view::bind_keys(cx);
    saved_dialog::bind_keys(cx);
    file_conflict_ui::bind_keys(cx);
    conflict_ui::bind_keys(cx);
    project_update_ui::bind_keys(cx);
    navigation_ui::bind_keys(cx);
    deleted_ui::bind_keys(cx);
    smart_merge_ui::bind_keys(cx);
    log_filter_ui::bind_keys(cx);
    log_period_ui::bind_keys(cx);
    log_paths_ui::bind_keys(cx);
    project_search_ui::bind_keys(cx);
    changes_ui::bind_keys(cx);
    commit_context_ui::bind_keys(cx);
    revision_browser_ui::bind_keys(cx);
    rollback_ui::bind_keys(cx);
    copy_path_ui::bind_keys(cx);
    editor_ui::bind_keys(cx);
    branch_compare_ui::bind_keys(cx);
    branch_get_ui::bind_keys(cx);
}

pub(crate) struct Hint(pub(crate) SharedString);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(5.))
            .bg(rgb(0x393b40))
            .text_color(rgb(TEXT))
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

pub(crate) fn icon(name: &'static str) -> Div {
    colored_icon(name, TEXT)
}
pub(crate) fn colored_icon(name: &'static str, color: u32) -> Div {
    div()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .text_color(rgb(TEXT))
        .child(
            if matches!(
                name,
                "folder"
                    | "app-logo"
                    | "branch-folder"
                    | "favorite"
                    | "not-favorite"
                    | "tag-ref"
                    | "current-branch"
                    | "current-branch-plain"
            ) {
                img(ImageSource::Resource(Resource::Embedded(name.into())))
                    .size(px(16.))
                    .into_any_element()
            } else {
                svg()
                    .path(name)
                    .size(px(16.))
                    .text_color(rgb(color))
                    .into_any_element()
            },
        )
}
pub(crate) fn tool(name: &'static str, title: &'static str) -> Stateful<Div> {
    tool_enabled(name, title, true)
}
pub(crate) fn tool_enabled(
    name: &'static str,
    title: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(title)
        .occlude()
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .when(enabled, |view| view.hover(|s| s.bg(rgb(0x33353b))))
        .opacity(if enabled { 1. } else { 0.4 })
        .child(icon(name))
        .tooltip(move |_, cx| cx.new(|_| Hint(title.into())).into())
}

fn window_button(name: &'static str, title: &'static str, hover: u32) -> Stateful<Div> {
    div()
        .id(title)
        .occlude()
        .w(px(47.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .hover(move |view| view.bg(rgb(hover)))
        .child(icon(name))
        .tooltip(move |_, cx| cx.new(|_| Hint(title.into())).into())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

pub(crate) fn button(label: &'static str) -> Stateful<Div> {
    div()
        .id(label)
        .occlude()
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(0x40434a))
        .hover(|s| s.bg(rgb(0x33353b)))
        .child(label)
}
pub(crate) fn checkbox(selected: bool) -> Div {
    inclusion_checkbox(if selected { 2 } else { 0 })
}
fn inclusion_checkbox(state: u8) -> Div {
    div()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .border_1()
        .rounded(px(3.))
        .border_color(rgb(0x5f6269))
        .when(state > 0, |d| {
            d.bg(rgb(0x3574f0))
                .border_color(rgb(0x3574f0))
                .when(state == 2, |d| d.child(colored_icon("check", 0xffffff)))
                .when(state == 1, |d| {
                    d.child(div().w(px(8.)).h(px(1.)).bg(rgb(0xffffff)))
                })
        })
}
fn panel() -> Div {
    div()
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_hidden()
        .bg(rgb(PANEL))
        .rounded(px(12.))
}

#[derive(Clone, Copy, PartialEq)]
enum Popup {
    Main,
    Settings,
    Notifications,
    Repositories,
    Branches,
    NavigationForm,
}
#[derive(Clone, Copy)]
enum Split {
    Left,
    Right,
    Message,
    Project,
    Branches,
    Markdown(Bounds<Pixels>),
    EditorGroup(u64, bool, Bounds<Pixels>),
}

struct Notification {
    message: String,
    deleted: Option<Arc<rustgit_client::branch_delete::DeletedBranch>>,
    merge_delete: Option<Arc<rustgit_client::branch_merge::DeleteOffer>>,
}

impl From<String> for Notification {
    fn from(message: String) -> Self {
        Self {
            message,
            deleted: None,
            merge_delete: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CommitFilesState {
    #[default]
    Idle,
    Loading(u64),
    Ready,
    Failed,
}

pub struct Client {
    main_window: WindowHandle<Client>,
    editors: editor_ui::State,
    comparison: Option<Entity<WorkingComparison>>,
    comparison_active: bool,
    comparison_tools_open: bool,
    comparison_editor_open: bool,
    comparison_get_window: Option<WindowHandle<GetDialog>>,
    rollback_window: Option<WindowHandle<rollback_ui::RollbackDialog>>,
    commit_context: commit_context_ui::State,
    revisions: revision_browser_ui::State,
    changes_menu: Option<changes_ui::Menu>,
    changes_menu_focus: FocusHandle,
    copy_paths: copy_path_ui::State,
    nav: Navigation,
    worker: Worker,
    progress: Entity<Progress>,
    epoch: u64,
    epochs: [u64; KIND_COUNT],
    push_window: Option<WindowHandle<PushDialog>>,
    open_push_pending: bool,
    merge_window: Option<WindowHandle<MergeExcluded>>,
    merge_pending: Option<(Vec<PathBuf>, Box<Request>)>,
    smart_merge_pending: Option<Box<rustgit_client::branch_merge::SmartMerge>>,
    smart_merge_window: Option<WindowHandle<SmartMergeDialog>>,
    branch_merge_resume: Option<rustgit_client::branch_merge::Continuation>,
    branch_conflicts_pending: bool,
    rejected_window: Option<WindowHandle<PushRejected>>,
    rejected_pending: Option<Box<rustgit_client::push::Rejected>>,
    git_preferences: Option<PushPreferences>,
    project_update_requested: Option<bool>,
    project_update_window: Option<WindowHandle<UpdateDialog>>,
    stash_tab: bool,
    shelf_tab: bool,
    shelves: Vec<rustgit_client::shelf::Shelf>,
    shelf_show_applied: bool,
    shelf_show_deleted: bool,
    saved_dialog: Option<WindowHandle<saved_dialog::SavedDialog>>,
    saved_menu: Option<Point<Pixels>>,
    saved_menu_cursor: usize,
    saved_menu_pointer: Option<Point<Pixels>>,
    saved_menu_focus: FocusHandle,
    stashes: Vec<rustgit_client::stash::Stash>,
    stash_selected: Option<String>,
    stash_selected_key: Option<String>,
    stash_files: Vec<PathBuf>,
    stash_rows: Vec<stash_view::Row>,
    stash_cursor: usize,
    stash_pending_file: Option<usize>,
    stash_focus: FocusHandle,
    stash_scroll: UniformListScrollHandle,
    stash_loading: bool,
    stash_preview_pending: bool,
    unstash_window: Option<WindowHandle<UnstashDialog>>,
    log_period: Option<WindowHandle<LogPeriod>>,
    log_paths: Option<WindowHandle<LogPaths>>,
    project_search: Option<WindowHandle<project_search_ui::Dialog>>,
    conflict_window: Option<WindowHandle<ConflictDialog>>,
    deleted_window: Option<WindowHandle<DeletedReview>>,
    rebase_window: Option<WindowHandle<RebaseDialog>>,
    rebase_pending: Option<(
        crate::rebase_ui::Continuation,
        Box<rustgit_client::push::RebaseConfirmation>,
    )>,
    repo: Option<Repository>,
    snapshot: Snapshot,
    history: HistoryCache,
    selection: Option<Commit>,
    pending_selection: Option<usize>,
    search_task: Option<Task<()>>,
    watch_task: Option<Task<()>>,
    pending_watch: u8,
    pending_project_watch: watch::DirectoryChanges,
    next_watch_refresh: Option<Instant>,
    watch_refresh_timer: Option<Task<()>>,
    watch_maximized: bool,
    watch_target: Option<watch::Target>,
    refreshing_status: bool,
    active_query: rustgit_client::log_filter::Filters,
    log_filters: LogFilters,
    refreshing: bool,
    selected_commit: Option<usize>,
    checked: HashSet<PathBuf>,
    selected_change: Option<usize>,
    change_selection: ChangeSelection,
    change_order: Vec<usize>,
    files: Vec<CommitFile>,
    commit_files_state: CommitFilesState,
    commit_files_scroll: UniformListScrollHandle,
    commit_files_grab: Option<Pixels>,
    tree: Vec<FileRow>,
    collapsed: HashSet<PathBuf>,
    diff: Entity<crate::diff_view::DiffView>,
    diff_title: SharedString,
    diff_open: bool,
    commit_preview: Option<editor_ui::CommitPreview>,
    working_diff: Option<editor_ui::WorkingFile>,
    message: Entity<Editor>,
    search: Entity<Editor>,
    focus: FocusHandle,
    changes_focus: FocusHandle,
    changes_scroll: UniformListScrollHandle,
    log_scroll: UniformListScrollHandle,
    status: String,
    operation_feedback: Option<(SharedString, bool)>,
    notifications: VecDeque<Notification>,
    notification_scroll: ScrollHandle,
    error: bool,
    busy: bool,
    amend: bool,
    popup: Option<Popup>,
    left_width: f32,
    right_width: f32,
    message_height: f32,
    split: Option<Split>,
    tracked_expanded: bool,
    change_grouped: bool,
    change_folders: std::collections::BTreeMap<usize, (rustgit_client::tree::Row, bool)>,
    change_collapsed: [HashSet<PathBuf>; 2],
    change_group_menu: Option<Point<Pixels>>,
    change_group_cursor: bool,
    untracked_expanded: bool,
    change_rows: Vec<Option<usize>>,
    untracked_group_row: Option<usize>,
    loading_more: bool,
    history_error: bool,
    history_diagnostics: bool,
    watch_diagnostics: bool,
    opening_repository: bool,
    welcome_main_size: Option<Size<Pixels>>,
    draft_task: Option<Task<()>>,
    draft_revision: Arc<AtomicU64>,
    observed_message_revision: u64,
    pending_commit_revision: Option<u64>,
}

impl Client {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::modal::enable_titlebar_drag(window);
        let (worker, events) = Worker::new();
        let progress = cx.new(|cx| {
            Progress::new(
                worker.progress_listener(),
                window
                    .window_handle()
                    .downcast::<Client>()
                    .expect("the main window"),
                cx,
            )
        });
        let focus = cx.focus_handle();
        let changes_focus = cx.focus_handle();
        cx.on_focus_in(&changes_focus, window, |_, _, cx| cx.notify())
            .detach();
        cx.on_focus_out(&changes_focus, window, |_, _, _, cx| cx.notify())
            .detach();
        window.focus(&focus);
        let message = cx.new(|cx| Editor::new("Commit Message", true, cx));
        let search = cx.new(|cx| Editor::new("Text or hash", false, cx));
        let message_focus = message.read(cx).focus.clone();
        cx.on_focus_in(&message_focus, window, |this, _, cx| {
            this.message.update(cx, |_, cx| cx.notify());
            cx.notify();
        })
        .detach();
        cx.on_focus_out(&message_focus, window, |this, _, _, cx| {
            this.message.update(cx, |_, cx| cx.notify());
            cx.notify();
        })
        .detach();
        cx.observe(&message, |this, _, cx| {
            let revision = this.message.read(cx).revision();
            if this.observed_message_revision != revision {
                this.observed_message_revision = revision;
                this.draft_revision.fetch_add(1, Ordering::AcqRel);
                this.schedule_draft(cx);
            }
            cx.notify();
        })
        .detach();
        let owner = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            owner
                .update(cx, |this, cx| this.save_draft_before_close(cx))
                .unwrap_or(true)
        });
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                let owner = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if !crate::modal::application_is_foreground() {
                            this.save_all_editors(true, cx);
                        }
                    });
                });
            }
            this.refresh_on_window_restore(window, cx);
            if window.is_window_active() && this.repo.is_some() && !this.busy {
                if this.watch_task.is_none() {
                    this.queue_all_editors();
                    if !this.refreshing {
                        this.pending_watch |= watch::CHANGES | watch::HISTORY;
                    }
                }
                this.flush_watch(cx);
                this.flush_editor_refresh(cx);
            }
            cx.notify();
        })
        .detach();
        cx.observe_window_bounds(window, |this, window, cx| {
            this.refresh_on_window_restore(window, cx);
        })
        .detach();
        cx.observe(&search, |this, _, cx| {
            this.filter_commits(cx);
            cx.notify();
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.accept(event, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let diff = cx.new(crate::diff_view::DiffView::new);
        cx.subscribe(
            &diff,
            |this, view, action: &crate::diff_view::ApplyBlock, cx| {
                if this.busy || this.editors.active_file_preview.is_none() {
                    return;
                }
                if view
                    .read(cx)
                    .working_path()
                    .is_some_and(|path| this.dirty_file(path))
                {
                    this.report_push_error(
                        "Save the open file before applying changes from the comparison.".into(),
                        cx,
                    );
                    return;
                }
                if let Some(request) = view.read(cx).apply_working(action) {
                    this.request(request, cx);
                }
            },
        )
        .detach();
        let mut client = Self {
            comparison: None,
            comparison_active: false,
            comparison_tools_open: false,
            comparison_editor_open: false,
            comparison_get_window: None,
            rollback_window: None,
            commit_context: commit_context_ui::State::new(cx),
            revisions: revision_browser_ui::State::new(cx),
            changes_menu: None,
            changes_menu_focus: cx.focus_handle(),
            copy_paths: copy_path_ui::State::default(),
            editors: editor_ui::State::new(cx),
            main_window: window
                .window_handle()
                .downcast::<Client>()
                .expect("the main window"),
            nav: Navigation::new(cx),
            worker,
            progress,
            epoch: 0,
            epochs: [0; KIND_COUNT],
            push_window: None,
            open_push_pending: false,
            merge_window: None,
            merge_pending: None,
            smart_merge_pending: None,
            smart_merge_window: None,
            branch_merge_resume: None,
            branch_conflicts_pending: false,
            rejected_window: None,
            rejected_pending: None,
            git_preferences: None,
            project_update_requested: None,
            project_update_window: None,
            stash_tab: false,
            shelf_tab: false,
            shelves: Vec::new(),
            shelf_show_applied: false,
            shelf_show_deleted: false,
            saved_dialog: None,
            saved_menu: None,
            saved_menu_cursor: 0,
            saved_menu_pointer: None,
            saved_menu_focus: cx.focus_handle(),
            stashes: Vec::new(),
            stash_selected: None,
            stash_selected_key: None,
            stash_files: Vec::new(),
            stash_rows: Vec::new(),
            stash_cursor: 0,
            stash_pending_file: None,
            stash_focus: cx.focus_handle(),
            stash_scroll: UniformListScrollHandle::new(),
            stash_loading: false,
            stash_preview_pending: false,
            unstash_window: None,
            log_period: None,
            log_paths: None,
            project_search: None,
            conflict_window: None,
            deleted_window: None,
            rebase_window: None,
            rebase_pending: None,
            repo: None,
            snapshot: Snapshot::default(),
            history: HistoryCache::default(),
            selection: None,
            pending_selection: None,
            search_task: None,
            watch_task: None,
            pending_watch: 0,
            pending_project_watch: watch::DirectoryChanges::default(),
            next_watch_refresh: None,
            watch_refresh_timer: None,
            watch_maximized: window.is_maximized(),
            watch_target: None,
            refreshing_status: false,
            active_query: rustgit_client::log_filter::Filters::default(),
            log_filters: LogFilters::new(cx),
            refreshing: false,
            selected_commit: None,
            checked: HashSet::new(),
            selected_change: None,
            change_selection: ChangeSelection::default(),
            change_order: Vec::new(),
            files: Vec::new(),
            commit_files_state: CommitFilesState::Idle,
            commit_files_scroll: UniformListScrollHandle::new(),
            commit_files_grab: None,
            tree: Vec::new(),
            collapsed: HashSet::new(),
            diff,
            diff_title: "".into(),
            diff_open: false,
            commit_preview: None,
            working_diff: None,
            message,
            search,
            focus,
            changes_focus,
            changes_scroll: UniformListScrollHandle::new(),
            log_scroll: UniformListScrollHandle::new(),
            status: String::new(),
            operation_feedback: None,
            notifications: VecDeque::new(),
            notification_scroll: ScrollHandle::new(),
            error: false,
            busy: false,
            amend: false,
            popup: None,
            left_width: 301.,
            right_width: 348.,
            message_height: 322.,
            split: None,
            tracked_expanded: true,
            change_grouped: rustgit_client::changes::directory_grouping(),
            change_folders: Default::default(),
            change_collapsed: Default::default(),
            change_group_menu: None,
            change_group_cursor: false,
            untracked_expanded: false,
            change_rows: Vec::new(),
            untracked_group_row: None,
            loading_more: false,
            history_error: false,
            history_diagnostics: std::env::var_os("RUSTGIT_HISTORY_DIAGNOSTICS").is_some(),
            watch_diagnostics: std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some(),
            opening_repository: false,
            welcome_main_size: None,
            draft_task: None,
            draft_revision: Arc::new(AtomicU64::new(0)),
            observed_message_revision: 0,
            pending_commit_revision: None,
        };
        if let Some(path) = path {
            client.request(Request::Open(path), cx);
        }
        client
    }

    pub(crate) fn restore_recent(&mut self, cx: &mut Context<Self>) {
        self.request(Request::RestoreRecent, cx);
    }

    fn request(&mut self, request: Request, cx: &mut Context<Self>) {
        self.request_with_activation(request, true, cx);
    }

    fn request_with_activation(
        &mut self,
        request: Request,
        activate_preview: bool,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if matches!(request, Request::ProjectFile(_)) {
            self.cancel_markdown_destination();
        }
        if let Request::ProjectFile(path) = &request
            && image_preview_ui::supports(path)
        {
            self.keep_search_jump_for(None);
            self.open_project_image(path.clone(), cx);
            return;
        }
        if let Request::ProjectFile(path) = &request {
            self.keep_search_jump_for(Some(path));
        }
        if let Request::ProjectFile(path) = &request
            && self.activate_existing_file(path, cx)
        {
            return;
        }
        if let Request::Open(path) | Request::OpenWithDraft(path, _) = &request
            && !self.guard_editors(editor_ui::After::Open(path.clone()), cx)
        {
            return;
        }
        if matches!(request, Request::Open(_) | Request::OpenWithDraft(..))
            && (!self.flush_navigation(cx) || !self.flush_comparison(cx))
        {
            return;
        }
        if matches!(request, Request::Open(_) | Request::OpenWithDraft(..)) {
            self.flush_editor_session(cx);
        }
        let request = match request {
            Request::Open(path) if self.repo.is_some() => {
                Request::OpenWithDraft(path, self.message.read(cx).text_owned())
            }
            Request::Refresh => self
                .history_refresh_target()
                .map_or(Request::Refresh, |id| {
                    Request::RefreshAtCommit(id.to_owned())
                }),
            other => other,
        };
        let kind = request.kind();
        let commit_files = matches!(&request, Request::CommitFiles(_));
        if activate_preview && matches!(request, Request::WorkingDiff(_) | Request::StashDiff(..)) {
            self.leave_file_preview(cx);
            self.nav.preview = None;
            self.nav.preview_path = None;
            self.comparison_active = false;
            if let Some(preview) = &mut self.commit_preview {
                preview.active = false;
            }
        }
        let mutation = kind == Kind::Mutation;
        if mutation || request.opens_repository() {
            self.cancel_project_reads();
            self.cancel_markdown_destination();
            self.project_update_requested = None;
        }
        let opening = request.opens_repository();
        let clear_feedback = mutation || opening;
        let silent_availability = matches!(request, Request::HistoryEditAvailability(_));
        let label = match &request {
            Request::RestoreRecent | Request::Open(_) | Request::OpenWithDraft(..) => {
                "Opening repository…"
            }
            Request::Refresh | Request::RefreshAtCommit(_) => "Refreshing…",
            Request::Status => "Refreshing changes…",
            Request::More(_)
            | Request::HistoryPages(_)
            | Request::Search(_)
            | Request::FilterLog(_) => "Applying Filters…",
            Request::Commit { .. } => "Committing…",
            Request::ApplyRollback(..) => "Rolling back changes…",
            Request::ApplyWorkingBlock(..) => "Applying change…",
            Request::DeleteWorkingFiles(..) => "Deleting files…",
            Request::Sync(SyncOperation::Push) | Request::Push { .. } => "Pushing…",
            Request::Sync(SyncOperation::Pull) | Request::UpdateProject(..) => "Updating…",
            Request::RecoverPush { .. } | Request::ResumePush(_) => "Updating and pushing…",
            Request::RestoreStash { .. } => "Restoring local changes…",
            Request::CreateStash(..) => "Stashing changes…",
            Request::RemoveStashes(_) => "Removing stashes…",
            Request::Shelve { .. } => "Shelving changes…",
            Request::ApplyShelf(..) => "Unshelving changes…",
            Request::DeleteBranch(_) => "Deleting branch…",
            Request::DeleteTrackedBranch(_) | Request::DeleteRemoteBranch(_) => {
                "Deleting remote branch…"
            }
            Request::UpdateBranch(_) => "Updating branch…",
            Request::RestoreBranch(_) => "Restoring branch…",
            Request::MergeBranch(..) | Request::SmartMerge(_) | Request::FinishBranchMerge(_) => {
                "Merging…"
            }
            Request::Sync(SyncOperation::Fetch) => "Fetching…",
            _ => "Loading…",
        };
        let epoch = self.epoch + 1;
        let commit_revision = if let Request::Commit { message, .. } = &request {
            (message.as_str() == &*self.message.read(cx).text())
                .then_some(self.message.read(cx).revision())
        } else {
            None
        };
        if self.worker.submit(epoch, self.repo.clone(), request) {
            if commit_files {
                self.commit_files_state = CommitFilesState::Loading(epoch);
            }
            if let Some(preview) = &mut self.commit_preview {
                if kind == Kind::CommitPreview {
                    preview.failed = false;
                } else if (mutation || opening) && preview.view.is_none() {
                    preview.failed = true;
                }
            }
            if mutation {
                self.pending_commit_revision = commit_revision;
            }
            if opening {
                self.opening_repository = true;
                self.draft_task.take();
                self.draft_revision.fetch_add(1, Ordering::AcqRel);
                self.message
                    .update(cx, |editor, _| editor.set_read_only(true));
            }
            if clear_feedback {
                self.operation_feedback = None;
            }
            if matches!(kind, Kind::Snapshot | Kind::Mutation) {
                if self.refreshing_status {
                    self.pending_watch |= watch::CHANGES;
                }
                if kind == Kind::Mutation || opening {
                    self.epochs.fill(epoch);
                    self.invalidate_editor_refresh();
                    self.refreshing = false;
                } else {
                    self.epochs[..6].fill(epoch);
                }
                self.epochs[Kind::LogNavigation as usize] = epoch;
                self.commit_context.cancel_navigation();
                self.loading_more = false;
                self.refreshing_status = false;
            }
            if matches!(kind, Kind::Selection | Kind::StashSelection) {
                self.epochs[Kind::Diff as usize] = epoch;
            }
            if kind == Kind::Stashes {
                self.epochs[Kind::StashSelection as usize] = epoch;
                self.epochs[Kind::Diff as usize] = epoch;
            }
            if kind == Kind::PushPlan {
                self.epochs[6..10].fill(epoch);
            }
            if kind == Kind::Snapshot {
                self.refreshing = true;
            }
            if kind == Kind::History {
                self.loading_more = true;
            }
            if kind == Kind::Stashes {
                self.stash_loading = true;
            }
            if kind == Kind::Status {
                self.refreshing_status = true;
            }
            self.epochs[kind as usize] = epoch;
            self.epoch = epoch;
            self.busy = mutation || opening;
            if !silent_availability
                && !matches!(
                    kind,
                    Kind::PushPlan
                        | Kind::PushHistory
                        | Kind::PushSelection
                        | Kind::Remote
                        | Kind::Preferences
                        | Kind::Draft
                        | Kind::LogUsers
                        | Kind::LogPathDirectory
                        | Kind::EditorRefresh
                        | Kind::EditorConflictDiff
                        | Kind::EditorSave
                )
            {
                self.status = label.into();
                self.error = false;
            }
        } else if commit_files {
            self.commit_files_state = CommitFilesState::Failed;
        } else if kind == Kind::CommitPreview {
            self.epoch = epoch;
            self.epochs[Kind::CommitPreview as usize] = epoch;
            self.worker.cancel_commit_preview(epoch);
            if let Some(preview) = &mut self.commit_preview {
                preview.failed = true;
            }
        } else if kind == Kind::History {
            self.loading_more = false;
            self.history_error = true;
        }
        cx.notify();
    }

    fn schedule_draft(&mut self, cx: &mut Context<Self>) {
        self.draft_task.take();
        if self.repo.is_none() || self.opening_repository {
            return;
        }
        let timer = cx.background_executor().timer(Duration::from_millis(500));
        self.draft_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                if this.busy {
                    this.schedule_draft(cx);
                } else {
                    this.request(
                        Request::SaveDraft {
                            message: this.message.read(cx).text_owned(),
                            revision: this.draft_revision.load(Ordering::Acquire),
                            current: this.draft_revision.clone(),
                        },
                        cx,
                    );
                }
            });
        }));
    }

    fn save_draft_before_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.has_editor_conflict() {
            return false;
        }
        if self.progress.read(cx).blocks_close() {
            return false;
        }
        if self.log_period.is_some() {
            return false;
        }
        if self.log_paths.is_some() {
            return false;
        }
        if self.saved_dialog.is_some() {
            return false;
        }
        if self.unstash_window.is_some() {
            return false;
        }
        if self.comparison_get_window.is_some() {
            return false;
        }
        if self.rollback_window.is_some() {
            return false;
        }
        if self.smart_merge_window.is_some() {
            return false;
        }
        if self.deleted_window.is_some() {
            return false;
        }
        if !self.guard_editors(editor_ui::After::CloseWindow, cx) {
            return false;
        }
        if !self.flush_navigation(cx) || !self.flush_comparison(cx) {
            return false;
        }
        self.dismiss_copy_paths(cx);
        self.draft_task.take();
        self.draft_revision.fetch_add(1, Ordering::AcqRel);
        let message = self.message.read(cx).snapshot();
        if let Some(repo) = &self.repo
            && let Err(error) = rustgit_client::draft::save(&repo.root, &message)
        {
            self.report_push_error(format!("Cannot save the commit draft: {error}"), cx);
            return false;
        }
        self.flush_editor_session(cx);
        self.close_detached_editors(cx);
        true
    }

    fn accept(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if event.epoch != self.epochs[event.kind as usize]
            && !matches!(event.kind, Kind::Mutation | Kind::EditorSave)
        {
            return;
        }
        self.progress
            .update(cx, |progress, cx| progress.finish(event.epoch, cx));
        if event.kind == Kind::LogPathDirectory {
            if let Some(dialog) = self.log_paths {
                let _ = dialog.update(cx, |dialog, _, cx| dialog.receive(event.result, cx));
            }
            return;
        }
        if matches!(
            event.kind,
            Kind::PushPlan | Kind::PushHistory | Kind::PushSelection | Kind::Remote
        ) {
            if let Some(dialog) = self.push_window {
                let _ = dialog.update(cx, |dialog, window, cx| dialog.accept(event, window, cx));
            }
            return;
        }
        let commit_revision = if event.kind == Kind::Mutation {
            self.busy = false;
            self.pending_commit_revision.take()
        } else {
            None
        };
        if event.kind == Kind::Mutation && self.comparison_get_window.is_some() {
            self.accept_comparison_get(event, cx);
            return;
        }
        if event.kind == Kind::Mutation && self.rollback_window.is_some() {
            self.accept_rollback(event, cx);
            return;
        }
        if matches!(event.kind, Kind::History | Kind::Snapshot) {
            self.loading_more = false;
        }
        if event.kind == Kind::Snapshot {
            self.refreshing = false;
            if self.opening_repository {
                self.opening_repository = false;
                self.busy = false;
                self.message
                    .update(cx, |editor, _| editor.set_read_only(false));
            }
        }
        if event.kind == Kind::Status {
            self.refreshing_status = false;
        }
        if event.kind == Kind::Stashes {
            self.stash_loading = false;
        }
        if event.kind == Kind::LogUsers {
            self.log_filters.loading_users = false;
        }
        if matches!(self.commit_files_state, CommitFilesState::Loading(epoch)
            if event.kind == Kind::Selection && event.epoch == epoch)
            && matches!(&event.result, Err(_) | Ok(Response::Cancelled))
        {
            self.commit_files_state = CommitFilesState::Failed;
        }
        if event.kind == Kind::CommitPreview
            && matches!(&event.result, Err(_) | Ok(Response::Cancelled))
            && let Some(preview) = &mut self.commit_preview
        {
            preview.failed = true;
        }
        if event.kind == Kind::ProjectFile
            && matches!(&event.result, Err(_) | Ok(Response::Cancelled))
        {
            self.cancel_markdown_destination();
        }
        if event.kind == Kind::LogNavigation
            && matches!(&event.result, Err(_) | Ok(Response::Cancelled))
        {
            self.commit_context.cancel_navigation();
        }
        match event.result {
            Ok(Response::Cancelled) => {
                self.status.clear();
                self.error = false;
                if event.kind == Kind::Snapshot {
                    self.log_filters.filters = self.active_query.clone();
                    self.search.update(cx, |editor, cx| {
                        editor.set_text(self.active_query.text.clone(), false, cx)
                    });
                }
                if event.kind == Kind::History {
                    self.history_error = true;
                }
            }
            Err(error) => {
                if event.kind == Kind::Diff && self.working_diff.is_some() {
                    self.diff.update(cx, |view, cx| {
                        view.show_empty_message("Could not load changes", cx)
                    });
                }
                if event.kind == Kind::EditorSave {
                    self.editor_save_failed(cx);
                    self.editor_save_error(error.to_string());
                }
                if event.kind == Kind::Mutation {
                    self.editor_save_failed(cx);
                    self.navigation_form_finished(Some(error.to_string()));
                }
                if event.kind == Kind::ProjectDirectory {
                    self.cancel_project_reads();
                }
                if event.kind == Kind::ProjectFile {
                    self.keep_search_jump_for(None);
                }
                if event.kind == Kind::History {
                    self.history_error = true;
                }
                self.status = error.to_string();
                self.notifications.push_back(self.status.clone().into());
                while self.notifications.len() > 30 {
                    self.notifications.pop_front();
                }
                self.error = true;
                self.operation_feedback = Some((self.status.clone().into(), true));
                if event.kind == Kind::Mutation && self.repo.is_some() {
                    self.request(Request::Refresh, cx);
                }
            }
            Ok(Response::NoRecentRepository) => {
                self.status.clear();
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!("STARTUP welcome");
                }
            }
            Ok(Response::Snapshot(repo, snapshot, page, listener, order, draft, focus)) => {
                self.history_error = false;
                let opened = draft.is_some();
                if opened {
                    self.nav.repository_opened();
                }
                let same = self.repo.as_ref().is_some_and(|r| r.root == repo.root);
                if !same || !snapshot.merging {
                    self.branch_merge_resume = None;
                }
                let branch_changed = self.snapshot.branch != snapshot.branch;
                if !same {
                    window.set_window_title(&format!("{} — GhostyGit", repo.name()));
                    for folders in &mut self.change_collapsed {
                        folders.clear();
                    }
                    self.change_group_menu = None;
                    self.leave_file_preview(cx);
                    self.close_commit_preview(cx);
                    self.editors.images.clear(cx);
                    self.editors.markdown.release_images(cx);
                    self.close_detached_editors(cx);
                    self.editors = editor_ui::State::new(cx);
                    self.revisions = revision_browser_ui::State::new(cx);
                    if let Some(comparison) = &self.comparison {
                        comparison.update(cx, |view, cx| view.release_preview(cx));
                    }
                    self.comparison = None;
                    self.comparison_active = false;
                    self.comparison_tools_open = false;
                    self.comparison_editor_open = false;
                }
                self.repo = Some(repo);
                if let Some(listener) = listener {
                    self.watch_task.take();
                    self.set_editor_watcher(None);
                    self.set_markdown_image_watcher(None);
                    self.watch_target = None;
                    self.pending_watch = 0;
                    self.pending_project_watch = watch::DirectoryChanges::default();
                    self.next_watch_refresh = None;
                    self.watch_refresh_timer.take();
                    match listener {
                        Ok(listener) => self.start_watching(listener, cx),
                        Err(error) => {
                            let message = format!("Automatic refresh is unavailable: {error}");
                            log::warn!("{message}");
                            self.notifications.push_back(message.into());
                            while self.notifications.len() > 30 {
                                self.notifications.pop_front();
                            }
                        }
                    }
                }
                if !same {
                    self.draft_task.take();
                    self.log_filters.filters.branches.clear();
                    self.log_filters.filters.users.clear();
                    self.log_filters.filters.paths.clear();
                    self.log_filters.filters.after = None;
                    self.log_filters.filters.before = None;
                    self.log_filters.users = None;
                    self.log_filters.loading_users = false;
                    self.log_filters.menu = None;
                    self.active_query = rustgit_client::log_filter::Filters::default();
                    self.draft_revision.fetch_add(1, Ordering::AcqRel);
                    self.amend = false;
                    self.message.update(cx, |editor, cx| {
                        editor.set_text(draft.unwrap_or_default(), false, cx)
                    });
                    self.observed_message_revision = self.message.read(cx).revision();
                    self.nav.repository_changed();
                    self.stash_tab = false;
                    self.shelf_tab = false;
                    self.shelves = Vec::new();
                    self.saved_menu = None;
                    self.stashes = Vec::new();
                    self.stash_selected = None;
                    self.stash_selected_key = None;
                    self.stash_files = Vec::new();
                    self.stash_rows = Vec::new();
                    self.change_rows = Vec::new();
                    self.stash_pending_file = None;
                    self.checked.clear();
                    self.change_selection = ChangeSelection::default();
                    self.selection = None;
                    self.clear_commit_files();
                    self.diff_open = false;
                    self.working_diff = None;
                    self.diff.update(cx, |view, cx| view.clear(cx));
                    self.checked.extend(
                        snapshot
                            .changes
                            .iter()
                            .filter(|c| !c.untracked())
                            .map(|c| c.path.clone()),
                    );
                }
                if snapshot.recovery_error != self.snapshot.recovery_error
                    && let Some(error) = &snapshot.recovery_error
                {
                    self.report_push_error(error.clone(), cx);
                }
                self.snapshot = snapshot;
                if !same
                    || branch_changed
                    || opened
                    || self.snapshot.branch == "HEAD"
                    || self.popup == Some(Popup::Branches)
                {
                    self.request(
                        Request::Navigation(self.snapshot.branch.clone(), self.nav.preferences()),
                        cx,
                    );
                    if self.nav.project_open && (!same || branch_changed || opened) {
                        self.reload_project(cx);
                    }
                }
                self.commit_context.dismiss();
                self.reset_history(page, self.snapshot.has_more);
                self.restore_history_focus(same, focus, cx);
                self.update_changes_model(order);
                self.filter_commits(cx);
                self.status.clear();
                if self.stash_tab || self.shelf_tab {
                    self.refresh_saved(cx);
                }
                if self.commit_files_state != CommitFilesState::Ready && !self.refreshing {
                    self.load_commit_files(cx);
                }
                self.refresh_working_preview(cx);
                if !same {
                    self.restore_editor_session(cx);
                }
            }
            Ok(Response::Status(changes, order)) => {
                if self.snapshot.changes != changes || self.change_order != order {
                    self.snapshot.changes = changes;
                    self.update_changes_model(order);
                }
                self.status.clear();
                self.refresh_working_preview(cx);
            }
            Ok(Response::CommitPatch(message)) => self.status = message,
            Ok(Response::CommitOperationPrepared(prepared)) => {
                self.receive_commit_prepared(prepared, cx)
            }
            Ok(Response::HistoryEditAvailability(id, availability)) => {
                self.receive_history_edit_availability(id, availability)
            }
            Ok(Response::HistoryEditPrepared(plan)) => self.receive_history_edit(plan, cx),
            Ok(Response::HistoryEditApplied(outcome)) => self.history_edit_applied(outcome, cx),
            Ok(Response::CopyPaths(paths)) => self.receive_copy_paths(paths, cx),
            Ok(Response::History(pages, loaded, has_more)) => {
                self.history.loaded = loaded;
                self.history.has_more = has_more;
                for page in pages {
                    self.history.insert(page);
                }
                self.status.clear();
                if let Some(index) = self.pending_selection.take() {
                    self.select_commit(index, cx);
                }
            }
            Ok(Response::LogRelatives(rows)) => {
                self.status.clear();
                self.receive_log_relatives(rows, cx);
            }
            Ok(Response::LogJump(page, loaded, has_more)) => {
                self.history.loaded = loaded;
                self.history.has_more = has_more;
                self.history.insert(page);
                self.status.clear();
                self.finish_log_jump(cx);
            }
            Ok(Response::HistoryReset(page, has_more, query)) => {
                if self.desired_log_filters(cx) != query {
                    self.refreshing = true;
                    self.filter_commits(cx);
                } else {
                    if self.watch_diagnostics {
                        rustgit_client::diagnostic!(
                            "LOG_FILTER text={:?} regex={} case={} branches={:?} commits={:?} users={:?} after={:?} before={:?} paths={:?} graph={:?} no_merges={} lanes={} dotted={}",
                            query.text,
                            query.regex,
                            query.match_case,
                            query.branches,
                            page.commits
                                .iter()
                                .take(20)
                                .map(|commit| commit.id.as_str())
                                .collect::<Vec<_>>(),
                            query.users,
                            query.after,
                            query.before,
                            query.paths,
                            query.graph,
                            query.no_merges,
                            page.graph_lanes(),
                            page.graph
                                .iter()
                                .flat_map(|row| &row.outgoing)
                                .filter(|edge| edge.dotted)
                                .count()
                        );
                    }
                    self.active_query = query;
                    self.history_error = false;
                    self.selection = None;
                    self.clear_commit_files();
                    if self.working_diff.is_none()
                        && !self.comparison_active
                        && !self.stash_tab
                        && !self.shelf_tab
                    {
                        self.diff_open = false;
                        self.diff.update(cx, |view, cx| view.clear(cx));
                    }
                    self.reset_history(page, has_more);
                    self.log_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    self.status.clear();
                }
            }
            Ok(Response::LogUsers(users)) => {
                self.log_filters.loading_users = false;
                self.log_filters.users = Some(users);
                self.rebuild_log_choices(cx);
            }
            Ok(Response::LogPathDirectory(_)) => {
                unreachable!("path chooser responses use their own window")
            }
            Ok(Response::Files(files)) => {
                if self.selection.is_some()
                    && self.commit_files_state == CommitFilesState::Loading(event.epoch)
                {
                    self.files = files;
                    self.rebuild_commit_file_tree();
                    self.commit_files_state = CommitFilesState::Ready;
                    self.status.clear();
                }
            }
            Ok(Response::CommitPreview(document)) => {
                self.receive_commit_preview(document, cx);
                self.status.clear();
            }
            Ok(Response::Diff(diff)) => {
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!(
                        "PREVIEW patch={:?}",
                        diff.patch.chars().take(1024).collect::<String>()
                    );
                }
                let title = self.diff_title.clone();
                self.diff.update(cx, |view, cx| {
                    view.set_document(
                        diff,
                        title.clone(),
                        std::path::Path::new(title.as_ref()),
                        cx,
                    )
                });
                self.diff_open = true;
                self.status.clear();
            }
            Ok(Response::WorkingPreview(mut preview)) => {
                if self.watch_diagnostics {
                    let doc = &preview.document;
                    let patch = if preview.edits.is_some() {
                        use std::fmt::Write;
                        let mut patch = String::new();
                        for row in doc
                            .rows()
                            .filter(|row| row.kind != rustgit_client::diff::RowKind::Context)
                        {
                            for (prefix, line) in [('-', &row.before), ('+', &row.after)] {
                                if let Some(line) = line {
                                    let value: String = doc.line(line).chars().take(256).collect();
                                    let _ = writeln!(patch, "{prefix}{value}");
                                }
                            }
                            if patch.len() >= 1024 {
                                break;
                            }
                        }
                        patch
                    } else {
                        doc.patch.chars().take(1024).collect()
                    };
                    rustgit_client::diagnostic!("PREVIEW patch={patch:?}");
                }
                if self.show_editable_working_preview(&mut preview, cx) {
                    self.diff.update(cx, |view, cx| view.clear(cx));
                } else {
                    let title = self.diff_title.clone();
                    self.diff
                        .update(cx, |view, cx| view.set_working(*preview, title, cx));
                }
                self.status.clear();
            }
            Ok(Response::WorkingBlockApplied) => self.request(Request::Status, cx),
            Ok(Response::WorkingFilesDeleted(count)) => {
                self.operation_feedback = Some((
                    format!("Deleted {count} file{}.", if count == 1 { "" } else { "s" }).into(),
                    false,
                ));
                if !self.refreshing_status {
                    self.request(Request::Status, cx);
                }
                self.reload_project(cx);
            }
            Ok(Response::BranchDeleted(deleted)) => {
                let deleted = Arc::new(*deleted);
                let message = deleted.message();
                self.status = message.clone();
                self.operation_feedback = Some((message.clone().into(), deleted.warning.is_some()));
                self.notifications.push_back(Notification {
                    message,
                    deleted: Some(deleted),
                    merge_delete: None,
                });
                while self.notifications.len() > 30 {
                    self.notifications.pop_front();
                }
                self.request(Request::Refresh, cx);
            }
            Ok(Response::BranchRestored(deleted, outcome)) => {
                self.branch_restore_finished(deleted, outcome, cx);
            }
            Ok(Response::BranchMerge(attempt)) => match attempt {
                rustgit_client::branch_merge::Attempt::Complete(outcome) => {
                    self.branch_merge_finished(outcome, cx)
                }
                rustgit_client::branch_merge::Attempt::Smart(smart) => {
                    self.smart_merge_pending = Some(Box::new(smart));
                    self.request(Request::Refresh, cx);
                }
            },
            Ok(Response::Mutation {
                message,
                committed,
                open_push,
                warning,
            }) => {
                self.navigation_form_finished(None);
                if committed && commit_revision == Some(self.message.read(cx).revision()) {
                    self.message.update(cx, |editor, cx| editor.clear(cx));
                }
                self.status = message.clone();
                self.operation_feedback = Some((message.clone().into(), warning));
                self.notifications.push_back(message.into());
                while self.notifications.len() > 30 {
                    self.notifications.pop_front();
                }
                self.open_push_pending = open_push;
                self.request(Request::Refresh, cx);
            }
            Ok(Response::MergeExcluded { excluded, retry }) => {
                self.status.clear();
                self.merge_pending = Some((excluded, retry));
            }
            Ok(Response::PushRejected(rejected)) => {
                self.report_push_error(rejected.message.clone(), cx);
                self.rejected_pending = Some(rejected);
                self.request(Request::Refresh, cx);
            }
            Ok(Response::RebaseConfirmation(recovery, confirmation)) => {
                self.report_push_error(recovery.rejected.message.clone(), cx);
                self.rebase_pending =
                    Some((crate::rebase_ui::Continuation::Push(recovery), confirmation));
                self.request(Request::Refresh, cx);
            }
            Ok(Response::ProjectUpdatePrompt(plan, preferences)) => {
                if let Some(force_show) = self.project_update_requested.take() {
                    self.open_project_update(plan, preferences, force_show, window, cx);
                }
            }
            Ok(Response::ProjectUpdateConfirmation(plan, skip_dialog, confirmation)) => {
                self.status.clear();
                self.rebase_pending = Some((
                    crate::rebase_ui::Continuation::Project(plan, skip_dialog),
                    confirmation,
                ));
            }
            Ok(Response::Preferences(preferences)) => {
                self.git_preferences = Some(preferences);
                if event.kind == Kind::Mutation {
                    self.operation_feedback = Some(("Git settings saved.".into(), false));
                    self.request(Request::Refresh, cx);
                }
            }
            Ok(Response::Stashes(stashes)) => self.receive_stashes(stashes, cx),
            Ok(Response::StashCreated(created, message)) => {
                if let Some(stash) = created {
                    self.leave_file_preview(cx);
                    self.stash_tab = true;
                    self.shelf_tab = false;
                    self.stash_selected = Some(stash.id);
                    self.stash_selected_key = Some(stash.selector);
                    self.diff_open = false;
                    self.working_diff = None;
                    self.diff.update(cx, |view, cx| view.clear(cx));
                }
                self.status = message.clone();
                self.operation_feedback = Some((message.into(), false));
                self.request(Request::Refresh, cx);
            }
            Ok(Response::Shelves(shelves)) => self.receive_shelves(shelves, cx),
            Ok(Response::Shelved(shelf)) => {
                self.shelf_tab = true;
                self.stash_tab = false;
                self.stash_selected = Some(shelf.oid);
                self.stash_selected_key = Some(shelf.id);
                self.status = "Changes shelved successfully".into();
                self.operation_feedback = Some((self.status.clone().into(), false));
                self.request(Request::Refresh, cx);
            }
            Ok(Response::Navigation(branches, recent, preferences, favorites, expansion)) => {
                self.receive_navigation(branches, recent, preferences, favorites, expansion, cx);
                self.rebuild_log_choices(cx);
            }
            Ok(Response::ProjectDirectory(directory)) => {
                self.receive_project_directory(directory, cx)
            }
            Ok(Response::ProjectFile(file)) => {
                self.comparison_active = false;
                self.receive_editor_file(file, cx);
            }
            Ok(Response::ProjectSaved(version)) => self.editor_saved(version, cx),
            Ok(Response::EditorRefreshed(id, expected, result)) => {
                self.receive_editor_refresh(id, expected, result, cx)
            }
            Ok(Response::EditorReloaded(id, expected, result)) => {
                self.receive_editor_reload(id, expected, result, cx)
            }
            Ok(Response::EditorConflictDiff(id, revision, result)) => {
                self.receive_editor_conflict_diff(id, revision, result, cx)
            }
            Ok(Response::RepositoryCloned(path) | Response::RepositoryInitialized(path)) => {
                self.navigation_form_finished(None);
                self.popup = None;
                self.open_repository_at(path, window, cx);
            }
            Ok(Response::DraftSaved) => {}
            Ok(Response::SelectedChanges(_)) => {}
            Ok(Response::StashFiles(id, files)) => {
                if self.stash_selected.as_ref() == Some(&id) {
                    self.status.clear();
                    self.stash_files = files;
                    if self.watch_diagnostics {
                        rustgit_client::diagnostic!(
                            "STASH selected={id} files={:?}",
                            self.stash_files
                        );
                    }
                    self.rebuild_stash_rows();
                    if self.stash_preview_pending {
                        self.stash_preview_pending = false;
                        self.preview_stash(cx);
                    }
                }
            }
            Ok(
                Response::PushPlan(..)
                | Response::PushHistory(..)
                | Response::PushFiles(..)
                | Response::PushClosed
                | Response::WorkingComparison(..)
                | Response::ComparisonDiff(..)
                | Response::ComparisonGetPrepared(..)
                | Response::ComparisonGetFinished(..)
                | Response::RollbackPrepared(..)
                | Response::RollbackFinished
                | Response::RemoteChecked
                | Response::RemoteAdded(_)
                | Response::RemoteCancelled,
            ) => {}
            Ok(Response::Conflicts(_) | Response::MergeFile(_) | Response::ConflictResolved(_)) => {
            }
        }
        // A log refresh cancels file reads. Restart an interrupted read after the log settles.
        if !self.refreshing
            && matches!(self.commit_files_state, CommitFilesState::Loading(epoch)
                if epoch != self.epochs[Kind::Selection as usize])
        {
            self.load_commit_files(cx);
        }
        self.flush_editor_saves(cx);
        self.finish_editor_saves(cx);
        self.flush_watch(cx);
        self.flush_editor_refresh(cx);
        if self.watch_diagnostics {
            self.change_diagnostics();
            if let Some((message, error)) = &self.operation_feedback {
                rustgit_client::diagnostic!(
                    "FEEDBACK error={error} message={:?}",
                    message.chars().take(1024).collect::<String>()
                );
            }
            rustgit_client::diagnostic!(
                "STATE kind={:?} branch={:?} changes={:?} selected_id={} loaded={} first_id={} diff_open={}",
                event.kind,
                self.snapshot.branch,
                self.snapshot
                    .changes
                    .iter()
                    .map(|change| &change.path)
                    .collect::<Vec<_>>(),
                self.selection.as_ref().map_or("none", |c| c.id.as_str()),
                self.history.loaded,
                self.history
                    .get(0)
                    .map_or("none", |(commit, _)| commit.id.as_str()),
                self.diff_open,
            );
        }
        if self.history_diagnostics {
            rustgit_client::diagnostic!(
                "HISTORY loaded={} cached_pages={} cached_bytes={} selected_row={} selected_id={} first_cached={} query={:?}",
                self.history.loaded,
                self.history.page_count(),
                self.history.retained_bytes(),
                self.selected_commit
                    .map_or_else(|| "none".into(), |row| row.to_string()),
                self.selection.as_ref().map_or("none", |c| c.id.as_str()),
                self.history.get(0).is_some(),
                self.active_query.text
            );
        }
        cx.notify();
    }

    fn start_watching(&mut self, listener: watch::Listener, cx: &mut Context<Self>) {
        self.set_editor_watcher(Some(listener.files()));
        self.set_markdown_image_watcher(Some(listener.markdown_images()));
        let target = listener.target();
        if let Some(comparison) = &self.comparison {
            comparison.update(cx, |view, _| view.set_watch_target(Some(target.clone())));
        }
        self.watch_target = Some(target);
        self.watch_task = Some(cx.spawn(async move |this, cx| {
            while listener.recv().await.is_ok() {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let flags = listener.take();
                let directories = listener.take_directories();
                let editor_paths = listener.files().take();
                let image_paths = listener.markdown_images().take();
                if this
                    .update(cx, |this, cx| {
                        this.pending_watch |= flags;
                        this.pending_project_watch.merge(directories);
                        this.queue_editor_paths(&editor_paths);
                        this.invalidate_markdown_images(&image_paths, cx);
                        this.flush_watch(cx);
                        this.flush_editor_refresh(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn flush_watch(&mut self, cx: &mut Context<Self>) {
        if self.pending_watch == 0 || self.busy || self.refreshing || self.refreshing_status {
            return;
        }
        let restored = self.pending_watch & WATCH_WINDOW_RESTORE != 0;
        if !restored
            && let Some(next) = self.next_watch_refresh
            && let Some(wait) = next.checked_duration_since(Instant::now())
            && !wait.is_zero()
        {
            if self.watch_refresh_timer.is_none() {
                self.watch_refresh_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        this.watch_refresh_timer.take();
                        this.flush_watch(cx);
                    });
                }));
            }
            return;
        }
        let flags = self.pending_watch;
        self.pending_watch = 0;
        if flags & watch::PREVIEW != 0
            && let Some(comparison) = &self.comparison
        {
            comparison.update(cx, |view, cx| view.refresh_preview(cx));
        }
        let epoch = self.epoch;
        self.request(
            if flags & watch::HISTORY != 0 {
                Request::Refresh
            } else {
                Request::Status
            },
            cx,
        );
        if self.epoch == epoch {
            self.pending_watch |= flags;
        } else {
            self.next_watch_refresh = Some(Instant::now() + WATCH_REFRESH_INTERVAL);
            self.watch_refresh_timer.take();
            let directories = std::mem::take(&mut self.pending_project_watch);
            if restored || directories.all {
                self.reload_project(cx);
            } else if !directories.paths.is_empty() {
                self.reload_project_directories(&directories.paths, cx);
            }
            if self.watch_diagnostics {
                rustgit_client::diagnostic!("AUTO_REFRESH restored={restored} flags={flags}");
            }
        }
    }

    fn refresh_on_window_restore(&mut self, window: &Window, cx: &mut Context<Self>) {
        let maximized = window.is_maximized();
        let was_maximized = std::mem::replace(&mut self.watch_maximized, maximized);
        let restored = crate::modal::take_minimized_restore(window);
        if (restored || maximized && !was_maximized) && self.repo.is_some() {
            self.pending_watch |= watch::CHANGES | watch::HISTORY | WATCH_WINDOW_RESTORE;
            self.flush_watch(cx);
        }
    }

    fn reset_history(&mut self, page: Arc<HistoryPage>, has_more: bool) {
        self.history.clear();
        self.pending_selection = None;
        self.history.loaded = page.commits.len();
        self.history.has_more = has_more;
        self.selected_commit = self
            .selection
            .as_ref()
            .and_then(|selected| page.commits.iter().position(|c| c.id == selected.id));
        self.history.insert(page);
    }

    fn filter_commits(&mut self, cx: &mut Context<Self>) {
        self.search_task.take();
        let query = self.desired_log_filters(cx);
        if query == self.active_query && !self.refreshing || self.repo.is_none() {
            return;
        }
        let timer = cx.background_executor().timer(Duration::from_millis(180));
        self.search_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                if this.desired_log_filters(cx) == query {
                    this.request(Request::FilterLog(query), cx);
                }
            });
        }));
    }
    fn rebuild_changes(&mut self) {
        self.change_rows.clear();
        self.change_folders.clear();
        self.untracked_group_row = None;
        for untracked in [false, true] {
            if !self
                .snapshot
                .changes
                .iter()
                .any(|change| change.untracked() == untracked)
            {
                continue;
            }
            if untracked {
                self.untracked_group_row = Some(self.change_rows.len());
            }
            self.change_rows.push(None);
            if if untracked {
                self.untracked_expanded
            } else {
                self.tracked_expanded
            } {
                if self.change_grouped {
                    self.append_change_tree(untracked);
                } else {
                    self.change_rows.extend(
                        self.change_order
                            .iter()
                            .copied()
                            .filter(|index| self.snapshot.changes[*index].untracked() == untracked)
                            .map(Some),
                    );
                }
            }
        }
        self.selected_change = match &self.change_selection.cursor {
            Some(ChangeKey::File(path)) => {
                self.snapshot.changes.iter().position(|c| c.path == *path)
            }
            _ => None,
        };
    }

    fn update_changes_model(&mut self, order: Vec<usize>) {
        let paths: HashSet<_> = self.snapshot.changes.iter().map(|c| &c.path).collect();
        self.checked.retain(|path| paths.contains(path));
        self.change_selection.retain(|key| match key {
            ChangeKey::File(path) => paths.contains(path),
            ChangeKey::Group(untracked) => self
                .snapshot
                .changes
                .iter()
                .any(|change| change.untracked() == *untracked),
            ChangeKey::Directory(path, untracked) => self
                .snapshot
                .changes
                .iter()
                .any(|change| change.untracked() == *untracked && change.path.starts_with(path)),
        });
        self.change_order = order;
        self.rebuild_changes();
    }

    fn change_key(&self, row: usize) -> ChangeKey {
        if let Some((folder, untracked)) = self.change_folders.get(&row) {
            return ChangeKey::Directory(folder.path.clone(), *untracked);
        }
        self.change_rows[row].map_or_else(
            || ChangeKey::Group(self.untracked_group_row == Some(row)),
            |index| ChangeKey::File(self.snapshot.changes[index].path.clone()),
        )
    }

    fn change_cursor_row(&self) -> Option<usize> {
        self.change_selection.cursor.as_ref().and_then(|key| {
            self.change_rows
                .iter()
                .enumerate()
                .position(|(row, entry)| match key {
                    ChangeKey::Directory(path, untracked) => self
                        .change_folders
                        .get(&row)
                        .is_some_and(|(folder, group)| folder.path == *path && group == untracked),
                    ChangeKey::File(path) => {
                        entry.is_some_and(|index| self.snapshot.changes[index].path == *path)
                    }
                    ChangeKey::Group(untracked) => {
                        entry.is_none()
                            && !self.change_folders.contains_key(&row)
                            && (self.untracked_group_row == Some(row)) == *untracked
                    }
                })
        })
    }

    fn choose_change(&mut self, row: usize, extend: bool, toggle: bool, cx: &mut Context<Self>) {
        let untracked_group_row = self.untracked_group_row;
        let rows = &self.change_rows;
        let changes = &self.snapshot.changes;
        let folders = &self.change_folders;
        let key_at = |row: usize| {
            if let Some((folder, untracked)) = folders.get(&row) {
                return ChangeKey::Directory(folder.path.clone(), *untracked);
            }
            rows[row].map_or_else(
                || ChangeKey::Group(untracked_group_row == Some(row)),
                |index| ChangeKey::File(changes[index].path.clone()),
            )
        };
        self.change_selection.choose_by(
            rows.len(),
            row,
            extend,
            toggle,
            |key| {
                (0..rows.len()).position(|row| match key {
                    ChangeKey::Directory(path, untracked) => folders
                        .get(&row)
                        .is_some_and(|(folder, group)| folder.path == *path && group == untracked),
                    ChangeKey::File(path) => {
                        rows[row].is_some_and(|index| changes[index].path == *path)
                    }
                    ChangeKey::Group(untracked) => {
                        rows[row].is_none()
                            && !folders.contains_key(&row)
                            && (untracked_group_row == Some(row)) == *untracked
                    }
                })
            },
            key_at,
        );
        self.selected_change = rows.get(row).copied().flatten();
        self.change_diagnostics();
        cx.notify();
    }

    fn change_diagnostics(&self) {
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "UI_CHANGE cursor={:?} selected={} checked={} diff_open={}",
                self.change_selection.cursor,
                self.change_selection.selected.len(),
                self.checked.len(),
                self.diff_open
            );
        }
    }

    fn show_working_diff(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_change {
            let change = &self.snapshot.changes[index];
            self.open_working_preview(
                editor_ui::WorkingFile {
                    path: change.path.clone(),
                    untracked: change.untracked(),
                },
                cx,
            );
        }
    }

    fn refresh_working_preview(&mut self, cx: &mut Context<Self>) {
        let Some(file) = &self.working_diff else {
            return;
        };
        let mut matching = self
            .snapshot
            .changes
            .iter()
            .filter(|change| change.path == file.path);
        let change = matching
            .clone()
            .find(|change| change.untracked() == file.untracked)
            .or_else(|| matching.next())
            .cloned();
        if let Some(change) = change {
            if image_preview_ui::supports(&file.path) {
                self.start_image_preview(image_preview_ui::Target::Working(change), cx);
            } else {
                self.diff.update(cx, |view, cx| {
                    view.show_empty_message("Loading changes…", cx)
                });
                self.request_with_activation(Request::WorkingDiff(change), false, cx);
            }
        } else {
            self.editors.images.clear(cx);
            self.diff.update(cx, |view, cx| view.clear(cx));
        }
    }

    fn move_change(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if self.change_rows.is_empty() {
            return;
        }
        let row = self.change_cursor_row().map_or(0, |i| {
            i.saturating_add_signed(delta)
                .min(self.change_rows.len() - 1)
        });
        self.choose_change(row, extend, false, cx);
        if !extend && self.working_diff.is_some() {
            self.show_working_diff(cx);
        }
        self.changes_scroll.scroll_to_item(
            row,
            if delta > 0 {
                ScrollStrategy::Bottom
            } else {
                ScrollStrategy::Top
            },
        );
    }

    fn next_change(&mut self, _: &NextChange, _: &mut Window, cx: &mut Context<Self>) {
        self.move_change(1, false, cx);
    }
    fn previous_change(&mut self, _: &PreviousChange, _: &mut Window, cx: &mut Context<Self>) {
        self.move_change(-1, false, cx);
    }
    fn extend_next_change(&mut self, _: &ExtendNextChange, _: &mut Window, cx: &mut Context<Self>) {
        self.move_change(1, true, cx);
    }
    fn extend_previous_change(
        &mut self,
        _: &ExtendPreviousChange,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_change(-1, true, cx);
    }
    fn first_change(&mut self, _: &FirstChange, _: &mut Window, cx: &mut Context<Self>) {
        if !self.change_rows.is_empty() {
            self.choose_change(0, false, false, cx);
            self.changes_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }
    fn last_change(&mut self, _: &LastChange, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.change_rows.len().checked_sub(1) else {
            return;
        };
        self.choose_change(row, false, false, cx);
        self.changes_scroll
            .scroll_to_item(row, ScrollStrategy::Bottom);
    }
    fn select_all_changes(&mut self, _: &SelectAllChanges, _: &mut Window, cx: &mut Context<Self>) {
        if !self.change_rows.is_empty() {
            self.choose_change(0, false, false, cx);
            self.choose_change(self.change_rows.len() - 1, true, false, cx);
        }
    }
    fn toggle_inclusion(&mut self, _: &ToggleInclusion, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.change_selection.matcher();
        let empty = self.change_selection.selected.is_empty();
        let paths: Vec<_> = self
            .snapshot
            .changes
            .iter()
            .filter(|change| empty || selected(change))
            .map(|change| change.path.clone())
            .collect();
        drop(selected);
        let exclude = paths.iter().all(|path| self.checked.contains(path));
        for path in paths {
            if exclude {
                self.checked.remove(&path);
            } else {
                self.checked.insert(path);
            }
        }
        self.change_diagnostics();
        cx.notify();
    }
    fn open_working_diff(&mut self, _: &ShowWorkingDiff, _: &mut Window, cx: &mut Context<Self>) {
        self.show_working_diff(cx);
    }
    fn collapse_changes(&mut self, _: &CollapseChanges, _: &mut Window, cx: &mut Context<Self>) {
        self.set_change_group(false, cx);
    }
    fn expand_changes(&mut self, _: &ExpandChanges, _: &mut Window, cx: &mut Context<Self>) {
        self.set_change_group(true, cx);
    }
    fn set_change_group(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if self.change_grouped {
            self.navigate_change_tree(expanded, cx);
            return;
        }
        let leaf = matches!(self.change_selection.cursor, Some(ChangeKey::File(_)));
        let untracked = match &self.change_selection.cursor {
            Some(ChangeKey::Group(value)) => *value,
            Some(ChangeKey::File(path)) => {
                if expanded {
                    return;
                }
                self.snapshot
                    .changes
                    .iter()
                    .find(|c| c.path == *path)
                    .is_some_and(|c| c.untracked())
            }
            None | Some(ChangeKey::Directory(..)) => return,
        };
        let was_expanded = if untracked {
            self.untracked_expanded
        } else {
            self.tracked_expanded
        };
        if !leaf && expanded && was_expanded {
            if let Some(row) = self.change_cursor_row()
                && self
                    .change_rows
                    .get(row + 1)
                    .is_some_and(|entry| entry.is_some())
            {
                self.choose_change(row + 1, false, false, cx);
            }
            return;
        }
        if !leaf && untracked {
            self.untracked_expanded = expanded;
        } else if !leaf {
            self.tracked_expanded = expanded;
        }
        self.rebuild_changes();
        if let Some(row) = self
            .change_rows
            .iter()
            .enumerate()
            .position(|(row, index)| {
                index.is_none() && (self.untracked_group_row == Some(row)) == untracked
            })
        {
            self.choose_change(row, false, false, cx);
        }
        cx.notify();
    }
    fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Repository".into()),
        });
        let main = self.main_window;
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = picker.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = main.update(cx, |this, window, cx| {
                    this.open_repository_at(path, window, cx)
                });
            }
        })
        .detach();
    }

    fn open_repository_at(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.repo.as_ref() else {
            self.request(Request::Open(path), cx);
            return;
        };
        if rustgit_client::navigation::same_path(&current.root, &path) {
            return;
        }
        let root = current.root.clone();
        let choice = window.prompt(
            PromptLevel::Info,
            "Open Project",
            Some("Open the project in this window or in a new window?"),
            &["This Window", "New Window", "Cancel"],
            cx,
        );
        cx.spawn(async move |owner, cx| {
            let choice = choice.await;
            let _ = owner.update(cx, |this, cx| {
                if this.busy || !this.repo.as_ref().is_some_and(|repo| repo.root == root) {
                    return;
                }
                match choice {
                    Ok(0) => this.request(Request::Open(path), cx),
                    Ok(1) => {
                        if let Err(error) = crate::open_client_window(Some(path), cx) {
                            this.report_push_error(
                                format!("Cannot open the project window: {error}"),
                                cx,
                            );
                        }
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }
    fn refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<Self>) {
        if self.repo.is_some() {
            self.queue_all_editors();
            self.request(Request::Refresh, cx);
            self.flush_editor_refresh(cx);
        }
    }
    fn commit_action(&mut self, _: &CommitAction, window: &mut Window, cx: &mut Context<Self>) {
        self.revisions.hide();
        self.comparison_tools_open = false;
        window.focus(&self.message.read(cx).focus);
        cx.notify();
    }

    fn focus_changes_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revisions.hide();
        self.comparison_tools_open = false;
        self.stash_tab = false;
        self.shelf_tab = false;
        window.focus(&self.changes_focus);
        cx.notify();
    }

    fn finish_main_drag(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_files_grab = None;
        if matches!(self.split, Some(Split::Markdown(_))) {
            if let Some(editor) = &self.nav.preview {
                window.focus(&editor.read(cx).focus);
            }
            if self.watch_diagnostics {
                self.log_markdown_width();
            }
        }
        if matches!(self.split, Some(Split::EditorGroup(..))) {
            self.split = None;
        }
        self.finish_branch_resize(cx);
    }
    fn push_action(&mut self, _: &PushAction, window: &mut Window, cx: &mut Context<Self>) {
        self.push_branch(None, window, cx);
    }

    fn push_branch(&mut self, source: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let request = match source {
            Some(branch) => Request::PushOpenBranch(branch, None),
            None => Request::PushOpen(None),
        };
        self.open_push(request, window, cx);
    }

    fn open_push(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.is_none() || self.busy {
            return;
        }
        if let Some(dialog) = self.push_window
            && dialog
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let parent = crate::modal::native_handle(window);
        let bounds = Bounds::new(
            window.bounds().center() - point(px(400.), px(271.)),
            size(px(800.), px(542.)),
        );
        let title: SharedString =
            format!("Push Commits to {}", self.repo.as_ref().unwrap().name()).into();
        let owner = cx.weak_entity();
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.clone()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(640.), px(400.))),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| PushDialog::new(owner, title, parent, window, cx)),
        ) {
            Ok(dialog) => {
                self.push_window = Some(dialog);
                self.request(request, cx);
            }
            Err(error) => {
                self.status = format!("Cannot open Push: {error}");
                self.error = true;
                self.operation_feedback = Some((self.status.clone().into(), true));
            }
        }
        cx.notify();
    }

    pub(crate) fn queue_push(&mut self, request: Request, cx: &mut Context<Self>) {
        let previous = self.epoch;
        self.request(request, cx);
        if self.epoch == previous
            && let Some(dialog) = self.push_window
        {
            let _ = dialog.update(cx, |dialog, _, cx| dialog.queue_failed(cx));
        }
    }

    pub(crate) fn push_closed(&mut self, cx: &mut Context<Self>) {
        self.push_window = None;
        self.nav.restore_focus = true;
        cx.notify();
        if !self.busy {
            self.request(Request::ClosePush, cx);
        }
    }

    pub(crate) fn report_push_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.status = message.clone();
        self.error = true;
        self.operation_feedback = Some((message.clone().into(), true));
        self.notifications.push_back(message.into());
        while self.notifications.len() > 30 {
            self.notifications.pop_front();
        }
        cx.notify();
    }
    fn pull_action(&mut self, _: &PullAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.is_none() || self.busy || self.project_update_window.is_some() {
            return;
        }
        let epoch = self.epoch;
        self.request(Request::LoadProjectUpdate, cx);
        if epoch != self.epoch {
            self.project_update_requested = Some(window.modifiers().shift);
        }
    }
    fn close_diff(&mut self, _: &CloseDiff, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_log_navigation() {
            cx.notify();
            return;
        }
        if self.log_filters.menu.take().is_some() {
            window.focus(&self.focus);
            cx.notify();
            return;
        }
        if self.popup.take().is_some() {
            window.focus(&self.focus);
            cx.notify();
            return;
        }
        if self.nav.preview.take().is_some() {
            self.nav.preview_path = None;
            window.focus(&self.nav.project_focus);
            cx.notify();
            return;
        }
        if self.commit_preview_active() {
            self.close_commit_preview(cx);
            return;
        }
        if let Some(id) = self.editors.active_file_preview {
            let working = self.working_diff.is_some();
            self.close_editor_tab(id, cx);
            window.focus(if working {
                &self.changes_focus
            } else {
                &self.nav.project_focus
            });
            return;
        }
        self.epoch += 1;
        self.epochs[Kind::Diff as usize] = self.epoch;
        let working = self.working_diff.is_some();
        self.diff_open = false;
        self.working_diff = None;
        self.diff.update(cx, |view, cx| view.clear(cx));
        window.focus(if working {
            &self.changes_focus
        } else {
            &self.focus
        });
        cx.notify();
    }
    fn rebuild_commit_file_tree(&mut self) {
        self.tree = rustgit_client::tree::rows_from(
            self.files.iter().map(|file| file.path.as_path()),
            &self.collapsed,
        );
    }

    fn commit_file_color(&self, row: &FileRow) -> u32 {
        if row.folder {
            return TEXT;
        }
        let status = self
            .files
            .binary_search_by(|file| file.path.cmp(&row.path))
            .ok()
            .map(|index| self.files[index].status);
        match status {
            Some(b'A') => 0x73bd79,
            Some(b'D') => 0x6f737a,
            Some(b'M' | b'R' | b'C' | b'T') => 0x70aeff,
            Some(b'U') => 0xde6a66,
            _ => TEXT,
        }
    }

    fn clear_commit_files(&mut self) {
        self.commit_files_state = CommitFilesState::Idle;
        self.commit_files_scroll = UniformListScrollHandle::new();
        self.commit_files_grab = None;
        self.files.clear();
        self.tree.clear();
    }

    fn load_commit_files(&mut self, cx: &mut Context<Self>) {
        if let Some(commit) = &self.selection {
            self.request(Request::CommitFiles(commit.id.clone()), cx);
        }
    }

    fn commit_files_message(&self) -> Option<&'static str> {
        match self.commit_files_state {
            CommitFilesState::Idle => None,
            CommitFilesState::Loading(_) => Some("Loading changes…"),
            CommitFilesState::Ready if self.files.is_empty() => Some("No changes"),
            CommitFilesState::Ready => None,
            CommitFilesState::Failed => Some("Could not load changes"),
        }
    }

    fn select_commit(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((commit, _)) = self.history.get(index) else {
            self.pending_selection = Some(index);
            if !self.loading_more && !self.refreshing {
                let offset = index / LOG_PAGE_SIZE * LOG_PAGE_SIZE;
                self.request(
                    if offset >= self.history.loaded {
                        Request::More(self.history.loaded)
                    } else {
                        Request::HistoryPages(vec![offset])
                    },
                    cx,
                );
            }
            return;
        };
        let commit = commit.clone();
        let id = &commit.id;
        let same = self
            .selection
            .as_ref()
            .is_some_and(|previous| previous.id == *id);
        if !same {
            self.clear_commit_files();
            self.cancel_log_navigation();
        }
        self.selected_commit = Some(index);
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("COMMIT_SELECTED index={index} id={id}");
        }
        self.selection = Some(commit);
        self.working_diff = None;
        self.diff_open = false;
        self.diff.update(cx, |view, cx| view.clear(cx));
        if matches!(
            self.commit_files_state,
            CommitFilesState::Idle | CommitFilesState::Failed
        ) {
            self.load_commit_files(cx);
        } else {
            cx.notify();
        }
    }
    fn next_commit(&mut self, _: &NextCommit, _: &mut Window, cx: &mut Context<Self>) {
        let index = self.selected_commit.map_or(0, |i| i + 1);
        if index < self.history.loaded + usize::from(self.history.has_more) {
            self.select_commit(index, cx);
            self.log_scroll
                .scroll_to_item(index, ScrollStrategy::Bottom);
        }
    }
    fn previous_commit(&mut self, _: &PreviousCommit, _: &mut Window, cx: &mut Context<Self>) {
        let index = self.selected_commit.unwrap_or(0).saturating_sub(1);
        if index < self.history.loaded {
            self.select_commit(index, cx);
            self.log_scroll.scroll_to_item(index, ScrollStrategy::Top);
        }
    }
    fn toggle_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(change) = self.snapshot.changes.get(index)
            && !self.checked.remove(&change.path)
        {
            self.checked.insert(change.path.clone());
        }
        cx.notify();
    }
    fn commit(&mut self, push: bool, cx: &mut Context<Self>) {
        if !self.can_commit(cx) {
            return;
        }
        let mut paths: Vec<_> = self.checked.iter().cloned().collect();
        for change in &self.snapshot.changes {
            if self.checked.contains(&change.path)
                && let Some(old) = &change.original_path
            {
                paths.push(old.clone());
            }
        }
        paths.sort();
        paths.dedup();
        self.request(
            Request::Commit {
                paths,
                message: self.message.read(cx).text_owned(),
                amend: self.amend,
                push,
                confirmed_exclusions: None,
            },
            cx,
        );
    }

    fn can_commit(&self, cx: &App) -> bool {
        self.commit_unavailable(cx).is_none()
    }

    fn commit_unavailable(&self, cx: &App) -> Option<&'static str> {
        if self.busy {
            Some("Wait for the current Git operation to finish")
        } else if self.saving_working_edit() {
            Some("Save the file edits before committing")
        } else if self.checked.is_empty() && !self.snapshot.merging {
            Some("Select changes to include in the commit")
        } else if self.message.read(cx).text().trim().is_empty() {
            Some("Enter a commit message")
        } else {
            None
        }
    }

    pub(crate) fn merge_confirmation_closed(
        &mut self,
        retry: Option<Box<Request>>,
        cx: &mut Context<Self>,
    ) {
        self.merge_window = None;
        if let Some(retry) = retry {
            self.request(*retry, cx);
        }
        cx.notify();
    }

    pub(crate) fn rejected_push_closed(&mut self, retry: Option<Request>, cx: &mut Context<Self>) {
        self.rejected_window = None;
        if let Some(retry) = retry {
            self.request(retry, cx);
        }
        cx.notify();
    }

    pub(crate) fn rebase_warning_closed(&mut self, retry: Option<Request>, cx: &mut Context<Self>) {
        self.rebase_window = None;
        if let Some(retry) = retry {
            self.request(retry, cx);
        }
        cx.notify();
    }

    fn open_rebase_warning(
        &mut self,
        continuation: crate::rebase_ui::Continuation,
        confirmation: Box<rustgit_client::push::RebaseConfirmation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = crate::modal::native_handle(window);
        let owner = cx.weak_entity();
        let title = RebaseDialog::title(confirmation.warning);
        let bounds = Bounds::new(
            window.bounds().center() - point(px(270.), px(140.)),
            size(px(540.), px(280.)),
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(540.), px(280.))),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    RebaseDialog::new(owner, continuation, confirmation, parent, window, cx)
                })
            },
        ) {
            Ok(dialog) => self.rebase_window = Some(dialog),
            Err(error) => {
                self.report_push_error(format!("Cannot open rebase confirmation: {error}"), cx)
            }
        }
    }

    fn open_rejected_push(
        &mut self,
        rejected: Box<rustgit_client::push::Rejected>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = crate::modal::native_handle(window);
        let owner = cx.weak_entity();
        let height = if rejected.merge_commits { 350. } else { 280. };
        let bounds = Bounds::new(
            window.bounds().center() - point(px(320.), px(height / 2.)),
            size(px(640.), px(height)),
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Push Rejected".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(580.), px(height))),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| PushRejected::new(owner, rejected, parent, window, cx)),
        ) {
            Ok(dialog) => self.rejected_window = Some(dialog),
            Err(error) => self.report_push_error(format!("Cannot open Push Rejected: {error}"), cx),
        }
    }

    fn open_merge_confirmation(
        &mut self,
        excluded: Vec<PathBuf>,
        retry: Box<Request>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = crate::modal::native_handle(window);
        let owner = cx.weak_entity();
        let bounds = Bounds::new(
            window.bounds().center() - point(px(290.), px(175.)),
            size(px(580.), px(350.)),
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Changes Excluded from Merge Commit".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(500.), px(280.))),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| MergeExcluded::new(owner, excluded, retry, parent, window, cx))
            },
        ) {
            Ok(dialog) => self.merge_window = Some(dialog),
            Err(error) => {
                self.report_push_error(format!("Cannot open merge confirmation: {error}"), cx)
            }
        }
    }

    fn new_repository(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose an empty folder for the new repository".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    this.request(Request::InitializeRepository(path), cx);
                });
            }
        })
        .detach();
    }

    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("welcome-screen")
            .bg(rgb(PANEL))
            .text_color(rgb(0xd1d3d9))
            .flex_1()
            .min_h_0()
            .flex()
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .w(px(224.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .px(px(12.))
                    .pt(px(26.))
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .pl(px(4.))
                            .child(
                                img(ImageSource::Resource(Resource::Embedded("app-logo".into())))
                                    .size(px(28.)),
                            )
                            .child(
                                div().flex().flex_col().child("GhostyGit").child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(MUTED))
                                        .child(env!("CARGO_PKG_VERSION")),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .h(px(33.))
                            .rounded(px(4.))
                            .bg(rgb(SELECTED))
                            .flex()
                            .items_center()
                            .px(px(22.))
                            .child("Projects"),
                    )
                    .child(div().flex_1())
                    .child(
                        tool("settings", "Settings")
                            .mb(px(12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.popup = Some(Popup::Settings);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(100.))
                    .child(
                        div()
                            .text_size(px(26.))
                            .line_height(px(34.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Welcome to GhostyGit"),
                    )
                    .child(
                        div()
                            .mt(px(17.))
                            .text_color(rgb(MUTED))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.))
                            .child("Create a new project to start from scratch.")
                            .child("Open an existing project from disk or version control."),
                    )
                    .child(
                        div()
                            .mt(px(45.))
                            .flex()
                            .items_start()
                            .gap(px(16.))
                            .child(welcome_tile("New Project", "add", self.busy).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if !this.busy {
                                        this.new_repository(cx);
                                    }
                                }),
                            ))
                            .child(
                                welcome_tile("Open", "folder", self.busy).on_click(cx.listener(
                                    |this, _, window, cx| {
                                        if !this.busy {
                                            this.open(&Open, window, cx);
                                        }
                                    },
                                )),
                            )
                            .child(
                                welcome_tile("Clone Repository", "branch", self.busy).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.clone_repository(window, cx);
                                    }),
                                ),
                            ),
                    )
                    .when(self.busy, |view| view.child(self.progress.clone()))
                    .when(!self.status.is_empty(), |view| {
                        view.child(
                            div()
                                .max_w(px(480.))
                                .mt(px(24.))
                                .px(px(15.))
                                .text_color(rgb(if self.error { 0xf57e84 } else { MUTED }))
                                .child(status_line(&self.status, self.error)),
                        )
                    }),
            )
            .into_any_element()
    }

    fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (resize_icon, resize_title) = if window.is_maximized() {
            ("window-restore", "Restore")
        } else {
            ("window-maximize", "Maximize")
        };
        div()
            .id("titlebar")
            .h(px(if self.repo.is_some() { 44. } else { 34. }))
            .when(self.repo.is_none(), |view| view.bg(rgb(PANEL)))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(12.))
            .window_control_area(WindowControlArea::Drag)
            .child(icon("app-logo"))
            .when(self.repo.is_none(), |view| {
                view.child(div().text_color(rgb(MUTED)).child("Welcome to GhostyGit"))
            })
            .when(self.repo.is_some(), |view| {
                view.child(
                    tool("menu", "Main Menu")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.popup = Some(Popup::Main);
                            cx.notify();
                        })),
                )
                .child(div().w(px(12.)))
                .child(self.repository_widget(cx))
                .child(div().w(px(14.)))
                .child(
                    tool("pull", "Update Project (Ctrl+T)")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pull_action(&PullAction, window, cx)
                        })),
                )
                .child(
                    tool("push", "Push (Ctrl+Shift+K)")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.push_action(&PushAction, window, cx)
                        })),
                )
                .child(self.branch_widget(cx))
            })
            .child(div().flex_1())
            .when(self.repo.is_some(), |view| {
                view.child(
                    tool("search", "Find in Files (Ctrl+Shift+F)")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_project_search(false, window, cx)
                        })),
                )
                .child(
                    tool("settings", "Settings")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.popup = Some(Popup::Settings);
                            this.git_preferences = None;
                            if this.repo.is_some() {
                                this.request(Request::LoadPreferences, cx);
                            }
                            cx.notify();
                        })),
                )
            })
            .child(div().w(px(6.)))
            .child(
                div()
                    .h_full()
                    .flex()
                    .flex_shrink_0()
                    .child(
                        window_button("window-minimize", "Minimize", 0x3b3d42)
                            .on_click(|_, window, _| window.minimize_window()),
                    )
                    .child(
                        window_button(resize_icon, resize_title, 0x3b3d42)
                            .on_click(|_, window, _| crate::modal::toggle_maximized(window)),
                    )
                    .child(
                        window_button("window-close", "Close", 0xc42b1c).on_click(cx.listener(
                            |this, _, window, cx| {
                                if this.save_draft_before_close(cx) {
                                    window.remove_window();
                                }
                            },
                        )),
                    ),
            )
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(42.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .pt(px(4.))
            .child(
                tool("commit-rail", "Commit (Alt+0)")
                    .size(px(32.))
                    .bg(rgb(0x40434a))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.focus_changes_panel(window, cx)),
                    ),
            )
            .child(
                tool("project-rail", "Project")
                    .size(px(32.))
                    .when(self.nav.project_open, |view| view.bg(rgb(0x3574f0)))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_project(window, cx))),
            )
            .when(self.comparison.is_some(), |view| {
                view.child(
                    tool("diff", "Changes")
                        .size(px(32.))
                        .when(self.comparison_tools_open, |view| view.bg(rgb(0x3574f0)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.comparison_tools_open = !this.comparison_tools_open;
                            if this.comparison_tools_open {
                                this.revisions.hide();
                            }
                            if this.comparison_tools_open
                                && let Some(comparison) = &this.comparison
                            {
                                window.focus(&comparison.read(cx).file_focus());
                            } else if this.comparison_active
                                && let Some(comparison) = &this.comparison
                            {
                                window.focus(&comparison.read(cx).editor_focus());
                            } else {
                                window.focus(&this.focus);
                            }
                            cx.notify();
                        })),
                )
            })
            .when(self.revisions.has_tabs(), |view| {
                view.child(self.revision_rail(cx))
            })
            .child(div().flex_1())
            .child(
                tool("vcs-rail", "Git (Alt+9)")
                    .size(px(32.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.activate_editor_tab(0, cx);
                        window.focus(&this.focus);
                        cx.notify();
                    })),
            )
    }

    fn change_row(&self, row: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let key = self.change_key(row);
        let row_selected = self.change_selection.selected.contains(&key);
        let selection_color = if (self.changes_focus.is_focused(window)
            || self.changes_menu.is_some())
            && window.is_window_active()
        {
            SELECTED
        } else {
            0x33353b
        };
        if self.change_folders.contains_key(&row) {
            return self.change_folder_row(row, row_selected, selection_color, cx);
        }
        if let Some(index) = self.change_rows[row] {
            let change = &self.snapshot.changes[index];
            let selected = self.checked.contains(&change.path);
            let color = if change.conflicted() {
                0xf57e84
            } else if change.untracked() {
                0xe88f89
            } else {
                match change.one_sided() {
                    Some(rustgit_client::diff::OneSided::Added) => 0x73bd79,
                    Some(rustgit_client::diff::OneSided::Removed) => 0x6f737a,
                    None => BLUE,
                }
            };
            div()
                .id(("change", index))
                .w_full()
                .h(px(24.))
                .px(px(12.))
                .pl(px(42. + self.change_depth(row) as f32 * 18.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(4.))
                .overflow_hidden()
                .when(row_selected, |d| d.bg(rgb(selection_color)))
                .when(!row_selected, |d| d.hover(|s| s.bg(rgb(0x2b2d31))))
                .child(
                    div()
                        .id(("check", index))
                        .child(checkbox(selected))
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if !matches!(event, ClickEvent::Mouse(_)) {
                                return;
                            }
                            cx.stop_propagation();
                            window.focus(&this.changes_focus);
                            this.choose_change(row, false, false, cx);
                            this.toggle_file(index, cx);
                            this.change_diagnostics();
                        })),
                )
                .child(file_icon(&change.path))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .gap(px(4.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(
                            div().text_color(rgb(color)).flex_shrink_0().child(
                                change
                                    .path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                            ),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_color(rgb(MUTED))
                                .child(
                                    change
                                        .path
                                        .parent()
                                        .filter(|parent| !parent.as_os_str().is_empty())
                                        .map_or_else(
                                            || {
                                                self.repo
                                                    .as_ref()
                                                    .map_or_else(String::new, |repo| repo.name())
                                            },
                                            |parent| parent.to_string_lossy().replace('\\', "/"),
                                        ),
                                ),
                        ),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !matches!(event, ClickEvent::Mouse(_)) {
                        return;
                    }
                    window.focus(&this.changes_focus);
                    let modifiers = event.modifiers();
                    this.choose_change(row, modifiers.shift, modifiers.control, cx);
                    if !modifiers.shift && !modifiers.control {
                        this.show_working_diff(cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_changes_context(Some(row), event.position, window, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element()
        } else {
            let untracked_header = self.untracked_group_row == Some(row);
            let (count, checked) = self
                .snapshot
                .changes
                .iter()
                .filter(|c| c.untracked() == untracked_header)
                .fold((0, 0), |(count, checked), change| {
                    (
                        count + 1,
                        checked + usize::from(self.checked.contains(&change.path)),
                    )
                });
            let expanded = if untracked_header {
                self.untracked_expanded
            } else {
                self.tracked_expanded
            };
            let all = count > 0 && checked == count;
            let any = checked > 0;
            div()
                .id(("group", row))
                .w_full()
                .h(px(24.))
                .flex()
                .items_center()
                .gap(px(7.))
                .rounded(px(4.))
                .when(row_selected, |d| d.bg(rgb(selection_color)))
                .child(
                    div()
                        .id(("group-expand", row))
                        .child(icon(if expanded { "down" } else { "right" }))
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if !matches!(event, ClickEvent::Mouse(_)) {
                                return;
                            }
                            cx.stop_propagation();
                            window.focus(&this.changes_focus);
                            if untracked_header {
                                this.untracked_expanded = !this.untracked_expanded;
                            } else {
                                this.tracked_expanded = !this.tracked_expanded;
                            }
                            this.rebuild_changes();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id(("group-check", row))
                        .child(inclusion_checkbox(if all {
                            2
                        } else if any {
                            1
                        } else {
                            0
                        }))
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if !matches!(event, ClickEvent::Mouse(_)) {
                                return;
                            }
                            cx.stop_propagation();
                            window.focus(&this.changes_focus);
                            this.choose_change(row, false, false, cx);
                            this.toggle_inclusion(&ToggleInclusion, window, cx);
                        })),
                )
                .child(
                    div()
                        .when(!untracked_header, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(if untracked_header {
                            "Unversioned Files"
                        } else {
                            "Changes"
                        }),
                )
                .child(div().text_color(rgb(MUTED)).child(file_count(count)))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !matches!(event, ClickEvent::Mouse(_)) {
                        return;
                    }
                    window.focus(&this.changes_focus);
                    let modifiers = event.modifiers();
                    this.choose_change(row, modifiers.shift, modifiers.control, cx);
                    if event.click_count() == 2 {
                        if untracked_header {
                            this.untracked_expanded = !this.untracked_expanded;
                        } else {
                            this.tracked_expanded = !this.tracked_expanded;
                        }
                        this.rebuild_changes();
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_changes_context(Some(row), event.position, window, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element()
        }
    }

    fn commit_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.stash_tab || self.shelf_tab {
            return self.stash_panel(cx);
        }
        panel()
            .w(px(self.left_width))
            .flex_1()
            .flex_shrink_0()
            .child(self.stash_tabs(cx))
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .child(tool("refresh", "Refresh Changes").on_click(
                        cx.listener(|this, _, window, cx| this.refresh(&Refresh, window, cx)),
                    ))
                    .child(
                        tool_enabled(
                            "revert",
                            if self.can_rollback() {
                                "Rollback (Ctrl+Alt+Z)"
                            } else if self.saving_working_edit() {
                                "Save file edits before rolling back"
                            } else {
                                "Select tracked changes to roll back"
                            },
                            self.can_rollback(),
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.start_rollback(window, cx)),
                        ),
                    )
                    .child(
                        tool_enabled(
                            "diff",
                            if self.selected_change.is_some() {
                                "Show Diff (Ctrl+D)"
                            } else {
                                "Select a changed file to view its diff"
                            },
                            self.selected_change.is_some(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.show_working_diff(cx))),
                    )
                    .child(
                        tool("fetch", "Fetch").on_click(cx.listener(|this, _, _, cx| {
                            this.request(Request::Sync(SyncOperation::Fetch), cx)
                        })),
                    )
                    .child(
                        tool_enabled(
                            "shelve",
                            if self.busy {
                                "Wait for the current Git operation to finish"
                            } else if self.checked.is_empty() {
                                "Select changes to shelve"
                            } else {
                                "Shelve Changes"
                            },
                            !self.busy && !self.checked.is_empty(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.shelve_checked(cx))),
                    )
                    .child(
                        tool_enabled(
                            "stash",
                            if self.busy {
                                "Wait for the current Git operation to finish"
                            } else {
                                "Stash Changes…"
                            },
                            !self.busy && self.repo.is_some(),
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_create_stash(window, cx)),
                        ),
                    )
                    .child(div().flex_1())
                    .child(tool("group-by", "Group By").on_click(cx.listener(
                        |this, event: &ClickEvent, window, cx| {
                            let position = event.position();
                            this.change_group_cursor = this.change_grouped;
                            window.focus(&this.changes_menu_focus);
                            this.change_group_menu = Some(point(
                                position
                                    .x
                                    .min(window.viewport_size().width - px(200.))
                                    .max(px(0.)),
                                position.y,
                            ));
                            cx.notify();
                        },
                    )))
                    .child(
                        tool("down", "Expand All").on_click(cx.listener(|this, _, _, cx| {
                            this.tracked_expanded = true;
                            this.untracked_expanded = true;
                            for folders in &mut this.change_collapsed {
                                folders.clear();
                            }
                            this.rebuild_changes();
                            cx.notify();
                        })),
                    ),
            )
            .child(crate::scrollbar::list_view(
                uniform_list(
                    "changes",
                    self.change_rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                        range.map(|row| this.change_row(row, window, cx)).collect()
                    }),
                )
                .w_full()
                .px(px(12.))
                .track_focus(&self.changes_focus)
                .key_context("ChangesTree")
                .on_action(cx.listener(Self::next_change))
                .on_action(cx.listener(Self::previous_change))
                .on_action(cx.listener(Self::extend_next_change))
                .on_action(cx.listener(Self::extend_previous_change))
                .on_action(cx.listener(Self::first_change))
                .on_action(cx.listener(Self::last_change))
                .on_action(cx.listener(Self::select_all_changes))
                .on_action(cx.listener(Self::toggle_inclusion))
                .on_action(cx.listener(Self::open_working_diff))
                .on_action(cx.listener(Self::collapse_changes))
                .on_action(cx.listener(Self::expand_changes))
                .on_action(cx.listener(Self::changes_context_key))
                .on_action(cx.listener(Self::rollback_changes_key))
                .on_action(cx.listener(Self::changes_jump_key))
                .on_action(cx.listener(Self::changes_add_key))
                .on_action(cx.listener(Self::delete_changes_key))
                .on_action(cx.listener(Self::copy_absolute_paths))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        this.open_changes_context(None, event.position, window, cx);
                        cx.stop_propagation();
                    }),
                ),
                &self.changes_scroll,
            ))
            .child(
                div()
                    .id("message-splitter")
                    .h(px(5.))
                    .flex_shrink_0()
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.split = Some(Split::Message);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .h(px(self.message_height))
                    .min_h(px(150.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .px(px(12.))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .id("amend")
                            .h(px(38.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(checkbox(self.amend))
                            .child("Amend last commit")
                            .child(icon("down"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.amend = !this.amend;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .p(px(8.))
                            .border_1()
                            .border_color(rgb(0x40434a))
                            .rounded(px(3.))
                            .font_family("JetBrains Mono")
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.message.update(cx, |editor, cx| {
                                        window.focus(&editor.focus);
                                        cx.notify();
                                    });
                                    if this.watch_diagnostics {
                                        rustgit_client::diagnostic!(
                                            "MESSAGE_FOCUS focused={}",
                                            this.message.read(cx).focus.is_focused(window)
                                        );
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(self.message.clone()),
                    )
                    .child(
                        div()
                            .h(px(44.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                button("Commit")
                                    .when_some(self.commit_unavailable(cx), |b, reason| {
                                        b.opacity(0.45).tooltip(move |_, cx| {
                                            cx.new(|_| Hint(reason.into())).into()
                                        })
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| this.commit(false, cx))),
                            )
                            .child(
                                button("Commit and Push…")
                                    .px(px(10.))
                                    .when_some(self.commit_unavailable(cx), |b, reason| {
                                        b.opacity(0.45).tooltip(move |_, cx| {
                                            cx.new(|_| Hint(reason.into())).into()
                                        })
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| this.commit(true, cx))),
                            )
                            .child(div().flex_1())
                            .child(tool("settings", "Git Settings").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.popup = Some(Popup::Settings);
                                    this.git_preferences = None;
                                    this.request(Request::LoadPreferences, cx);
                                    cx.notify();
                                },
                            ))),
                    ),
            )
            .into_any_element()
    }

    fn log_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some((commit, graph)) = self.history.get(index) else {
            return div()
                .id(("loading-commit", index))
                .h(px(ROW))
                .px(px(14.))
                .text_color(rgb(MUTED))
                .child("Loading…")
                .on_click(cx.listener(move |this, _, _, cx| this.select_commit(index, cx)))
                .into_any_element();
        };
        let graph = graph.clone();
        let graph_width = self.history.graph_lanes.max(1) as f32 * 19. + 9.;
        let refs = references::parse(&commit.decorations);
        let label = references::compact(&refs, &self.snapshot.branch);
        let selected = self.selected_commit == Some(index);
        let label_background = if selected { SELECTED } else { PANEL };
        let tooltip: SharedString = refs
            .iter()
            .map(|reference| reference.name)
            .collect::<Vec<_>>()
            .join("\n")
            .into();
        let reference = div()
            .id(("references", index))
            .max_w(px(180.))
            .h(px(21.))
            .px(px(4.))
            .mr(px(2.))
            .flex()
            .items_center()
            .flex_shrink_0()
            .overflow_hidden()
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .when(label.detached, |d| {
                d.child(div().text_color(rgb(0xf5d273)).child("Detached HEAD"))
            })
            .child(reference_icon(label.colors, label_background))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(label.name.to_owned()),
            )
            .tooltip(move |_, cx| cx.new(|_| Hint(tooltip.clone())).into());
        div()
            .id(("commit", index))
            .w_full()
            .h(px(ROW))
            .flex()
            .items_center()
            .rounded(px(4.))
            .pr(px(8.))
            .overflow_hidden()
            .when(selected, |d| d.bg(rgb(SELECTED)))
            .when(!selected, |d| d.hover(|s| s.bg(rgb(0x2a2c31))))
            .child(graph_cell(graph, graph_width))
            .child(
                div()
                    .flex_1()
                    .w_0()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(commit.subject.clone()),
            )
            .when(!refs.is_empty(), |d| d.child(reference))
            .child(
                div()
                    .w(px(98.))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(commit.author.clone()),
            )
            .child(
                div()
                    .w(px(132.))
                    .flex_shrink_0()
                    .pl(px(8.))
                    .whitespace_nowrap()
                    .child(commit.date.clone()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _| window.focus(&this.commit_context.log_focus)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_commit_context(index, event.position, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.select_commit(index, cx)))
            .into_any_element()
    }

    fn log_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.history.loaded + usize::from(self.history.has_more);
        let measured_row = ((-f32::from(self.log_scroll.0.borrow().base_handle.offset().y) / ROW)
            .max(0.) as usize)
            .min(count.saturating_sub(1));
        let toolbar = div()
            .h(px(36.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(2.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .w(px(220.))
                    .h(px(30.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(0x40434a))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("search"))
                    .child(div().flex_1().h(px(20.)).child(self.search.clone()))
                    .child(self.log_text_options(cx)),
            )
            .child(self.log_branch_button(cx))
            .child(self.log_detail_button(log_filter_ui::Menu::User, cx))
            .child(self.log_detail_button(log_filter_ui::Menu::Date, cx))
            .child(self.log_detail_button(log_filter_ui::Menu::Paths, cx))
            .child(
                button("Unpushed")
                    .when(self.log_filters.filters.unpushed_only, |view| {
                        view.bg(rgb(SELECTED))
                    })
                    .tooltip(|_, cx| {
                        cx.new(|_| Hint("Show commits missing from fetched remote branches".into()))
                            .into()
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.log_filters.filters.unpushed_only =
                            !this.log_filters.filters.unpushed_only;
                        this.filter_commits(cx);
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(self.log_graph_options(cx))
            .child(
                tool("refresh", "Refresh Log").on_click(
                    cx.listener(|this, _, window, cx| this.refresh(&Refresh, window, cx)),
                ),
            );
        let listing = uniform_list(
            "history",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                this.history.touch_range(range.clone());
                if !this.refreshing && !this.loading_more && !this.history_error && !this.busy {
                    let end = range.end.min(this.history.loaded);
                    let offsets: Vec<_> = if end > range.start {
                        (range.start / LOG_PAGE_SIZE..=(end - 1) / LOG_PAGE_SIZE)
                            .map(|p| p * LOG_PAGE_SIZE)
                            .filter(|offset| !this.history.contains_page(*offset))
                            .take(3)
                            .collect()
                    } else {
                        Vec::new()
                    };
                    if !offsets.is_empty() {
                        this.loading_more = true;
                        cx.defer_in(window, move |this, _, cx| {
                            this.request(Request::HistoryPages(offsets), cx)
                        });
                    } else if range.end > this.history.loaded && this.history.has_more {
                        this.loading_more = true;
                        cx.defer_in(window, |this, _, cx| {
                            this.request(Request::More(this.history.loaded), cx)
                        });
                    }
                }
                range
                    .map(|row| {
                        if row < this.history.loaded {
                            this.log_row(row, cx)
                        } else {
                            div()
                                .id("more-history")
                                .h(px(ROW))
                                .px(px(14.))
                                .child(if this.history_error {
                                    "Retry loading history"
                                } else {
                                    "Loading…"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.history_error = false;
                                    this.loading_more = true;
                                    this.request(Request::More(this.history.loaded), cx);
                                }))
                                .into_any_element()
                        }
                    })
                    .collect()
            }),
        )
        .with_width_from_item(Some(measured_row))
        .track_focus(&self.commit_context.log_focus)
        .key_context("CommitLog")
        .on_action(cx.listener(Self::copy_commit_key))
        .on_action(cx.listener(Self::commit_new_branch_key))
        .on_action(cx.listener(Self::commit_message_key))
        .on_action(cx.listener(Self::commit_parent_key))
        .on_action(cx.listener(Self::commit_child_key))
        .on_action(cx.listener(Self::commit_context_key));
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .overflow_hidden()
            .child(
                div()
                    .w(px(38.))
                    .h_full()
                    .flex_shrink_0()
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(8.))
                    .gap(px(8.))
                    .child(icon("right"))
                    .child(
                        svg()
                            .path("branches-label")
                            .w(px(14.))
                            .h(px(51.))
                            .text_color(rgb(TEXT)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(toolbar)
                    .when(count != 0 || self.refreshing, |view| {
                        view.child(crate::scrollbar::list_view(listing, &self.log_scroll))
                    })
                    .when(count == 0 && !self.refreshing, |view| {
                        view.child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(8.))
                                .text_color(rgb(MUTED))
                                .child("No commits matching filters")
                                .child(button("Reset filters").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.log_filters.filters =
                                            rustgit_client::log_filter::Filters {
                                                graph: this.log_filters.filters.graph,
                                                regex: this.log_filters.filters.regex,
                                                match_case: this.log_filters.filters.match_case,
                                                ..Default::default()
                                            };
                                        this.search.update(cx, |editor, cx| {
                                            editor.set_text(String::new(), false, cx)
                                        });
                                        this.filter_commits(cx);
                                    },
                                ))),
                        )
                    }),
            )
    }

    fn commit_files_scrollbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let scroll = self.commit_files_scroll.0.borrow().base_handle.clone();
        div()
            .id("commit-files-scrollbar")
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .w(px(10.))
            .child(
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        if let Some(thumb) = scroll_thumb(&scroll) {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.left() + px(2.), thumb.top()),
                                    size(px(7.), thumb.size.height),
                                ),
                                rgb(0x55565b),
                            ));
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let scroll = this.commit_files_scroll.0.borrow().base_handle.clone();
                    if let Some(thumb) = scroll_thumb(&scroll) {
                        let y = event.position.y;
                        let grab = if y >= thumb.top() && y <= thumb.bottom() {
                            y - thumb.top()
                        } else {
                            thumb.size.height / 2.
                        };
                        this.commit_files_grab = Some(grab);
                        this.move_commit_scrollbar(y, cx);
                        cx.stop_propagation();
                    }
                }),
            )
    }

    fn move_commit_scrollbar(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(grab) = self.commit_files_grab else {
            return;
        };
        let scroll = self.commit_files_scroll.0.borrow().base_handle.clone();
        if let Some(thumb) = scroll_thumb(&scroll) {
            let bounds = scroll.bounds();
            let travel = bounds.size.height - thumb.size.height;
            let fraction = ((y - grab - bounds.top()) / travel).clamp(0., 1.);
            scroll.set_offset(point(
                scroll.offset().x,
                -scroll.max_offset().height * fraction,
            ));
            cx.notify();
        }
    }

    fn details_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let commit = self.selection.as_ref();
        div()
            .w(px(self.right_width))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .border_l_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .child(div().flex_1())
                    .child(
                        tool_enabled("down", "Expand Commit Files", !self.files.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.collapsed.clear();
                                this.rebuild_commit_file_tree();
                                cx.notify();
                            })),
                    ),
            )
            .when(!self.files.is_empty(), |view| {
                view.child(
                    div()
                        .h(px(28.))
                        .flex_shrink_0()
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(icon("down"))
                        .child(icon("folder"))
                        .child(
                            div()
                                .text_color(rgb(MUTED))
                                .child(file_count(self.files.len())),
                        ),
                )
            })
            .when_some(self.commit_files_message(), |view, message| {
                view.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(px(26.))
                        .gap(px(8.))
                        .text_color(rgb(MUTED))
                        .child(message)
                        .when(
                            self.commit_files_state == CommitFilesState::Failed,
                            |view| {
                                view.child(button("Retry").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.load_commit_files(cx);
                                    },
                                )))
                            },
                        ),
                )
            })
            .when(self.commit_files_message().is_none(), |view| {
                view.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(
                            uniform_list(
                                "commit-files",
                                self.tree.len(),
                                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                    range
                                        .map(|index| {
                                            let row = &this.tree[index];
                                            let path = row.path.clone();
                                            let folder = row.folder;
                                            div()
                                                .id(("commit-file", index))
                                                .h(px(26.))
                                                .pl(px(34. + row.depth as f32 * 18.))
                                                .pr(px(8.))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .hover(|s| s.bg(rgb(0x33353b)))
                                                .child(if folder {
                                                    colored_icon(
                                                        if this.collapsed.contains(&row.path) {
                                                            "right"
                                                        } else {
                                                            "down"
                                                        },
                                                        MUTED,
                                                    )
                                                } else {
                                                    file_icon(&row.path)
                                                })
                                                .when(folder, |d| d.child(icon("folder")))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .text_color(
                                                            rgb(this.commit_file_color(row)),
                                                        )
                                                        .whitespace_nowrap()
                                                        .child(row.label.clone()),
                                                )
                                                .when(folder, |d| {
                                                    d.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_color(rgb(MUTED))
                                                            .child(file_count(row.file_count)),
                                                    )
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if folder {
                                                        if !this.collapsed.remove(&path) {
                                                            this.collapsed.insert(path.clone());
                                                        }
                                                        this.rebuild_commit_file_tree();
                                                        cx.notify();
                                                    } else if let Some(commit) = &this.selection {
                                                        let id = commit.id.clone();
                                                        this.open_commit_preview(
                                                            id,
                                                            path.clone(),
                                                            cx,
                                                        );
                                                    }
                                                }))
                                        })
                                        .collect()
                                }),
                            )
                            .track_scroll(self.commit_files_scroll.clone())
                            .size_full(),
                        )
                        .child(self.commit_files_scrollbar(cx)),
                )
            })
            .child(
                div()
                    .h(px(240.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .when_some(commit, |d, commit| {
                        d.child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(commit.subject.clone()),
                        )
                        .child(div().text_color(rgb(BLUE)).child(format!(
                            "{}  {} <{}>",
                            &commit.id[..7],
                            commit.author,
                            commit.email
                        )))
                        .child(
                            div()
                                .text_color(rgb(MUTED))
                                .child(format!("committed on {}", commit.date)),
                        )
                        .child(
                            div().child(
                                commit
                                    .decorations
                                    .replace("refs/heads/", "")
                                    .replace("refs/remotes/", "")
                                    .replace("refs/tags/", ""),
                            ),
                        )
                    })
                    .when(commit.is_none(), |d| {
                        d.text_color(rgb(MUTED))
                            .child("Select a commit to view its details")
                    }),
            )
    }

    fn diff_panel(&self, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.editors.working_view.as_ref().map_or_else(
                || self.diff.clone().into_any_element(),
                |view| view.clone().into_any_element(),
            ))
    }

    fn splitter(&self, id: &'static str, split: Split, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(id)
            .w(px(5.))
            .h_full()
            .flex_shrink_0()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.split = Some(split);
                    cx.notify();
                }),
            )
    }

    fn git_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(preferences) = &self.git_preferences else {
            return div()
                .mt(px(16.))
                .text_color(rgb(MUTED))
                .child(if self.repo.is_some() {
                    "Loading Git settings…"
                } else {
                    "Open a repository to change Git settings."
                })
                .into_any_element();
        };
        let method = preferences.update_method.unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .mt(px(16.))
            .child(
                div().child("Update method:").flex().gap(px(10.)).children(
                    [
                        (UpdateMethod::Merge, "Merge"),
                        (UpdateMethod::Rebase, "Rebase"),
                    ]
                    .into_iter()
                    .map(|(value, label)| {
                        button(label)
                            .when(value == method, |button| button.bg(rgb(0x2f5eb9)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(preferences) = &mut this.git_preferences {
                                    preferences.update_method = Some(value);
                                }
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(
                div()
                    .id("auto-update-rejected-push")
                    .flex()
                    .gap(px(8.))
                    .child(checkbox(preferences.auto_update))
                    .child("Auto-update if push of the current branch was rejected")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(preferences) = &mut this.git_preferences {
                            preferences.auto_update = !preferences.auto_update;
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn notification_cards(&self, cx: &mut Context<Self>) -> AnyElement {
        let cards = div()
            .id("notification-cards")
            .max_h(px(400.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(
                self.notifications
                    .iter()
                    .enumerate()
                    .map(|(index, notice)| {
                        div()
                            .id(("notification", index))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(notice.message.clone())
                            .when_some(notice.merge_delete.as_ref(), |view, offer| {
                                let offer = offer.clone();
                                let enabled = self.repo.as_ref().is_some_and(|repo| {
                                    rustgit_client::navigation::same_path(&repo.root, &offer.root)
                                });
                                let label = format!("Delete {}", offer.branch.name);
                                view.child(
                                    button("")
                                        .child(label)
                                        .opacity(if enabled { 1. } else { 0.4 })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_after_merge(offer.clone(), cx)
                                        })),
                                )
                            })
                            .when_some(notice.deleted.as_ref(), |view, deleted| {
                                let enabled = self.repo.as_ref().is_some_and(|repo| {
                                    rustgit_client::navigation::same_path(&repo.root, &deleted.root)
                                });
                                let review = deleted.clone();
                                let tracked = deleted.clone();
                                let deleted = deleted.clone();
                                view.child(
                                    button("Restore")
                                        .opacity(if enabled { 1. } else { 0.4 })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if enabled && !this.busy {
                                                this.popup = None;
                                                this.request(
                                                    Request::RestoreBranch(deleted.clone()),
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                                .when(enabled && tracked.tracked.is_some(), |view| {
                                    view.child(self.delete_tracked_button(tracked, cx))
                                })
                                .when(review.unmerged, |view| {
                                    view.child(
                                        button("View Commits")
                                            .opacity(if enabled { 1. } else { 0.4 })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if enabled {
                                                    this.open_deleted_review(
                                                        review.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            })),
                                    )
                                })
                            })
                    }),
            );
        crate::scrollbar::viewport(
            cards,
            &self.notification_scroll,
            "notifications-scrollbar",
            Axis::Vertical,
        )
        .into_any_element()
    }

    fn delete_tracked_button(
        &self,
        deleted: Arc<rustgit_client::branch_delete::DeletedBranch>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button("Delete Tracked Branch")
            .when(self.busy, |view| view.opacity(0.5))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.busy {
                    this.popup = None;
                    this.request(Request::DeleteTrackedBranch(deleted.clone()), cx);
                }
            }))
    }

    fn tracked_branch_notice(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (feedback, _) = self.operation_feedback.as_ref()?;
        let notice = self
            .notifications
            .iter()
            .rev()
            .find(|notice| notice.message == feedback.as_ref())?;
        let deleted = notice.deleted.clone()?;
        let tracked = deleted.tracked.as_ref()?;
        if !self
            .repo
            .as_ref()
            .is_some_and(|repo| rustgit_client::navigation::same_path(&repo.root, &deleted.root))
        {
            return None;
        }
        let name = tracked
            .reference
            .strip_prefix("refs/heads/")
            .unwrap_or(&tracked.reference);
        Some(
            div()
                .id("tracked-branch-notice")
                .absolute()
                .right(px(36.))
                .bottom(px(40.))
                .max_w(relative(0.85))
                .w(px(370.))
                .p(px(12.))
                .rounded(px(7.))
                .bg(rgb(0x303238))
                .shadow_lg()
                .occlude()
                .flex()
                .flex_col()
                .gap(px(8.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(notice.message.clone()))
                        .child(
                            tool("close", "Dismiss").on_click(cx.listener(|this, _, _, cx| {
                                this.operation_feedback = None;
                                cx.notify();
                            })),
                        ),
                )
                .child(div().child(format!("Delete '{}/{name}' on the remote?", tracked.remote)))
                .child(div().child(self.delete_tracked_button(deleted, cx))),
        )
    }

    fn overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(popup) = self.popup else {
            return div().into_any_element();
        };
        if matches!(
            popup,
            Popup::Repositories | Popup::Branches | Popup::NavigationForm
        ) {
            return self.navigation_overlay(popup, cx);
        }
        let (title, detail, action) = match popup {
            Popup::Settings => ("Settings", "Version Control | Git".into(), "OK"),
            Popup::Notifications => ("Notifications", String::new(), "Close"),
            Popup::Main => (
                "Main Menu",
                self.repo
                    .as_ref()
                    .map_or_else(String::new, Repository::name),
                "Open…",
            ),
            Popup::Repositories | Popup::Branches | Popup::NavigationForm => unreachable!(),
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000060))
            .child(
                div()
                    .w(px(580.))
                    .min_h(px(230.))
                    .bg(rgb(CHROME))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(0x40434a))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(42.))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .child(title)
                            .child(div().flex_1())
                            .child(tool("close", "Close Dialog").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.popup = None;
                                    cx.notify();
                                },
                            ))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(100.))
                            .p(px(20.))
                            .bg(rgb(PANEL))
                            .child(detail)
                            .when(popup == Popup::Notifications, |view| {
                                view.child(self.notification_cards(cx))
                            })
                            .when(popup == Popup::Settings, |d| d.child(self.git_settings(cx))),
                    )
                    .child(
                        div()
                            .h(px(54.))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .child(button(action).bg(rgb(0x2f5eb9)).on_click(cx.listener(
                                move |this, _, window, cx| match popup {
                                    Popup::Main => this.open(&Open, window, cx),
                                    Popup::Settings => {
                                        if let Some(preferences) = &this.git_preferences {
                                            let method =
                                                preferences.update_method.unwrap_or_default();
                                            let automatic = preferences.auto_update;
                                            let previous = this.epoch;
                                            this.request(
                                                Request::SavePreferences { method, automatic },
                                                cx,
                                            );
                                            if this.epoch != previous {
                                                this.popup = None;
                                            }
                                        } else if this.repo.is_none() {
                                            this.popup = None;
                                            cx.notify();
                                        }
                                    }
                                    _ => {
                                        this.popup = None;
                                        cx.notify();
                                    }
                                },
                            )))
                            .child(button("Cancel").on_click(cx.listener(|this, _, _, cx| {
                                this.popup = None;
                                cx.notify();
                            }))),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Client {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_editors(window, cx);
        self.focus_log_navigation(window);
        self.present_editor_conflict(window, cx);
        self.present_copy_paths(window, cx);
        if self.nav.restore_focus {
            self.nav.restore_focus = false;
            window.focus(&self.focus);
        }
        if let Some((excluded, retry)) = self.merge_pending.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.open_merge_confirmation(excluded, retry, window, cx)
            });
        }
        if let Some(smart) = self.smart_merge_pending.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.open_smart_merge(smart, window, cx)
            });
        }
        if self.branch_conflicts_pending && !self.refreshing {
            self.branch_conflicts_pending = false;
            cx.defer_in(window, |this, window, cx| this.open_conflicts(window, cx));
        }
        if let Some(rejected) = self.rejected_pending.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.open_rejected_push(rejected, window, cx)
            });
        }
        if let Some((recovery, confirmation)) = self.rebase_pending.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.open_rebase_warning(recovery, confirmation, window, cx)
            });
        }
        self.focus_commit_confirmation(window);
        if let Some(plan) = self.commit_context.pending_message.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.open_commit_message(plan, window, cx)
            });
        }
        if self.open_push_pending && !self.refreshing {
            self.open_push_pending = false;
            cx.defer_in(window, |this, window, cx| {
                this.push_action(&PushAction, window, cx)
            });
        }
        if self.repo.is_none() && !self.opening_repository && self.welcome_main_size.is_none() {
            self.welcome_main_size = Some(window.viewport_size());
            cx.defer_in(window, |_, window, _| {
                window.resize(size(px(800.), px(650.)))
            });
        }
        if self.repo.is_some()
            && let Some(previous) = self.welcome_main_size.take()
        {
            cx.defer_in(window, move |_, window, _| window.resize(previous));
        }
        div()
            .id("git-client")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(20.))
            .track_focus(&self.focus)
            .key_context("GitClient")
            .on_action(cx.listener(Self::tab_reopen_key))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(|this, _: &project_search_ui::FindFiles, window, cx| {
                this.open_project_search(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &project_search_ui::ReplaceFiles, window, cx| {
                this.open_project_search(true, window, cx)
            }))
            .on_action(cx.listener(Self::commit_action))
            .on_action(cx.listener(|this, _: &FocusChanges, window, cx| this.focus_changes_panel(window, cx)))
            .on_action(cx.listener(Self::push_action))
            .on_action(cx.listener(Self::pull_action))
            .on_action(cx.listener(Self::close_diff))
            .on_action(cx.listener(Self::save_editor))
            .on_action(cx.listener(Self::close_file_action))
            .on_action(cx.listener(|this, _: &editor_ui::NextTab, window, cx| this.cycle_editor(1, window, cx)))
            .on_action(cx.listener(|this, _: &editor_ui::PreviousTab, window, cx| this.cycle_editor(-1, window, cx)))
            .on_action(cx.listener(Self::next_commit))
            .on_action(cx.listener(Self::previous_commit))
            .on_action(cx.listener(|this, _: &navigation_ui::Project, window, cx| {
                this.toggle_project(window, cx)
            }))
            .on_action(cx.listener(Self::navigation_new_branch))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if this.commit_files_grab.is_some() {
                    if event.pressed_button == Some(MouseButton::Left) {
                        this.move_commit_scrollbar(event.position.y, cx);
                    } else {
                        this.commit_files_grab = None;
                    }
                }
                if let Some(split) = this.split {
                    match split {
                        Split::Left => {
                            this.left_width = (f32::from(event.position.x) - 42.).clamp(240., 500.)
                        }
                        Split::Right => {
                            this.right_width = (f32::from(window.viewport_size().width)
                                - 40.
                                - f32::from(event.position.x))
                            .clamp(240., 600.)
                        }
                        Split::Message => {
                            this.message_height = (f32::from(window.viewport_size().height)
                                - 26.
                                - if this.nav.project_open {
                                    this.nav.project_height + 8.
                                } else {
                                    0.
                                }
                                - f32::from(event.position.y))
                            .clamp(150., 500.)
                        }
                        Split::Project => {
                            this.nav.project_height = (f32::from(window.viewport_size().height)
                                - 26.
                                - f32::from(event.position.y)
                                - 4.)
                                .clamp(
                                    160.,
                                    (f32::from(window.viewport_size().height) - 400.).max(160.),
                                );
                        }
                        Split::Branches => {
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.resize_branch_popup(event.position);
                            }
                        }
                        Split::EditorGroup(id, down, bounds) => {
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.resize_editor_group(id, down, bounds, event.position, cx);
                            } else { this.split=None; }
                        }
                        Split::Markdown(bounds) => {
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.resize_markdown(bounds, event.position.x);
                            } else {
                                this.split = None;
                            }
                        }
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(Self::finish_main_drag),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(Self::finish_main_drag),
            )
            .child(self.titlebar(window, cx))
            .when(self.repo.is_none(), |view| {
                if self.opening_repository {
                    view.child(div().flex_1().flex().items_center().justify_center().child("Opening repository…"))
                } else {
                    view.child(self.welcome(cx))
                }
            })
            .when(self.repo.is_some(), |view| {
                view
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.rail(cx))
                    .child(self.left_panels(cx))
                    .child(self.splitter("left-splitter", Split::Left, cx))
                    .child(self.editor_workspace(
                        panel()
                            .flex_1()
                            .min_w_0()
                            .when(self.editor_tab_placement() == rustgit_client::editor_tab_settings::Placement::Bottom, |view| view.flex_col_reverse())
                            .child(
                                div().relative().flex().flex_col().flex_shrink_0()
                                    .when(self.editor_tab_placement() == rustgit_client::editor_tab_settings::Placement::Bottom, |view| view.flex_col_reverse())
                                    .child(self.editor_tab_drop_surface(0, cx))
                                    .children(self.pinned_editor_tabs(cx))
                                    .child(
                                div()
                                    .h(px(42.))
                                    .flex_shrink_0()
                                    .px(px(8.))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .when(self.editor_tab_placement() == rustgit_client::editor_tab_settings::Placement::Bottom, |view| view.border_t_1())
                                    .when(self.editor_tab_placement() != rustgit_client::editor_tab_settings::Placement::Bottom, |view| view.border_b_1())
                                    .border_color(rgb(BORDER))
                                    .child(self.measure_primary_tab_row())
                                    .child(self.editor_tabs(cx))
                                    .when_some(
                                        self.comparison
                                            .clone()
                                            .filter(|_| self.comparison_editor_open),
                                        |view, comparison| {
                                            let title = comparison.read(cx).editor_title();
                                            view.child(
                                                div()
                                                    .id("working-comparison-tab")
                                                    .on_mouse_down(MouseButton::Right, cx.listener(|this,event: &MouseDownEvent,window,cx| {cx.stop_propagation();this.open_tab_context(editor_ui::TabTarget::Comparison,event.position,window,cx);}))
                                                    .occlude()
                                                    .h(px(28.))
                                                    .min_w(px(80.))
                                                    .max_w(px(520.))
                                                    .px(px(9.))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .rounded(px(5.))
                                                    .bg(rgb(if self.comparison_active {
                                                        0x233558
                                                    } else {
                                                        CHROME
                                                    }))
                                                    .child(editor_ui::tab_title(title))
                                                    .child(
                                                        tool("close", "Close Changes Preview (Ctrl+F4)")
                                                            .size(px(16.))
                                                            .flex_shrink_0()
                                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.close_working_comparison_editor(window, cx);
                                                            })),
                                                    )
                                                    .on_mouse_down(MouseButton::Middle, cx.listener(|this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.close_working_comparison_editor(window, cx);
                                                    }))
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            cx.stop_propagation();
                                                            this.comparison_active = true;
                                                            if this.watch_diagnostics {
                                                                rustgit_client::diagnostic!(
                                                                    "COMPARISON_TAB active=true"
                                                                );
                                                            }
                                                            if let Some(comparison) =
                                                                &this.comparison
                                                            {
                                                                comparison.update(cx, |view, cx| view.resume_preview(cx));
                                                                let focus = comparison
                                                                    .read(cx)
                                                                    .editor_focus();
                                                                let expected=window.focused(cx);
                                                                let owner=cx.weak_entity();
                                                                let id=comparison.entity_id();
                                                                window.on_next_frame(
                                                                    move |window, cx| {
                                                                        let _=owner.update(cx,|client,_|{
                                                                            if client.popup.is_none() && client.comparison_active && client.comparison_editor_open && client.comparison.as_ref().is_some_and(|view|view.entity_id()==id) && expected.as_ref().is_none_or(|expected|expected.is_focused(window)) {window.focus(&focus);}
                                                                        });
                                                                    },
                                                                );
                                                            }
                                                            cx.notify();
                                                        },
                                                    )),
                                            )
                                        },
                                    )
                                    .child(div().flex_1())
                                    .when(
                                        !self.comparison_active
                                            && self.diff_open && self.nav.preview.is_none(),
                                        |d| {
                                            d.child(tool("close", "Close Diff (Escape)").on_click(
                                                cx.listener(|this, _, window, cx| {
                                                    this.close_diff(&CloseDiff, window, cx)
                                                }),
                                            ))
                                        },
                                    )
                                    .child(self.markdown_controls(cx))
                                    .child(self.log_more_button(cx))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .relative()
                                    .when(
                                        !self.comparison_active
                                            && !self.diff_open
                                            && !self.commit_preview_active()
                                            && self.editors.active_file_preview.is_none()
                                            && !self.primary_session_pending()
                                            && self.nav.preview.is_none(),
                                        |d| {
                                            d.child(self.log_panel(cx))
                                                .child(self.splitter(
                                                    "right-splitter",
                                                    Split::Right,
                                                    cx,
                                                ))
                                                .child(self.details_panel(cx))
                                        },
                                    )
                                    .when(
                                        !self.comparison_active
                                            && self.diff_open
                                            && !self.commit_preview_active()
                                            && !self.editors.images.active()
                                            && self.nav.preview.is_none(),
                                        |d| d.child(self.diff_panel(cx)),
                                    )
                                    .when(!self.comparison_active && self.editors.active_file_preview.is_some()
                                        && self.editors.images.active(), |view| {
                                        view.child(self.editors.images.content(None, |client| &mut client.editors.images, cx))
                                    })
                                    .when(self.commit_preview_active(), |view| {
                                        view.child(self.commit_preview_content(cx))
                                    })
                                    .when_some(
                                        self.comparison.clone().filter(|_| self.comparison_active),
                                        |view, comparison| {
                                            view.child(comparison.read(cx).editor())
                                        },
                                    )
                                    .when_some(
                                        self.nav
                                            .preview
                                            .clone()
                                            .filter(|_| !self.comparison_active),
                                        |view, editor| {
                                            view.child(self.file_editor_area(editor, cx))
                                        },
                                    )
                                    .when_some(self.primary_session_content(cx), |view, content| view.child(content))
                                    .child(self.editor_tab_content_drop_surface(0, cx)),
                            ),
                        cx,
                    ))
                    .child(
                        div()
                            .w(px(40.))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .pt(px(4.))
                            .child(tool("notifications", "Notifications").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.popup = Some(Popup::Notifications);
                                    cx.notify();
                                },
                            ))),
                    ),
            )
            .child(
                div()
                    .h(px(32.))
                    .flex_shrink_0()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("branch").size(px(12.)))
                    .child(
                        div()
                            .h(px(20.))
                            .min_w_0()
                            .flex_1()
                            .text_color(rgb(
                                if self
                                    .operation_feedback
                                    .as_ref()
                                    .map_or(self.error, |(_, error)| *error)
                                {
                                    0xf57e84
                                } else {
                                    MUTED
                                },
                            ))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(if let Some((message, error)) = &self.operation_feedback {
                                status_line(message, *error)
                            } else if self.status.is_empty() {
                                self.repo.as_ref().map_or_else(
                                    || "Open a Git repository".into(),
                                    |r| r.root.to_string_lossy().into_owned(),
                                )
                            } else {
                                status_line(&self.status, self.error)
                            }),
                    )
                    .child(self.progress.clone())
                    .when_some(
                        self.notifications
                            .iter()
                            .rev()
                            .filter_map(|notice| notice.deleted.as_ref())
                            .find(|deleted| {
                                self.repo.as_ref().is_some_and(|repo| {
                                    rustgit_client::navigation::same_path(&repo.root, &deleted.root)
                                })
                            }),
                        |view, deleted| {
                            let review = deleted.clone();
                            let deleted = deleted.clone();
                            view.when(review.unmerged, |view| {
                                view.child(button("View Commits").on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.open_deleted_review(review.clone(), window, cx)
                                    },
                                )))
                            })
                            .child(button("Restore").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if !this.busy {
                                        this.request(Request::RestoreBranch(deleted.clone()), cx);
                                    }
                                },
                            )))
                        },
                    )
                    .when(!self.snapshot.saved_updates.is_empty(), |view| {
                        view.child(
                            button("View saved changes…").on_click(
                                cx.listener(|this, _, _, cx| this.open_saved_changes(cx)),
                            ),
                        )
                    })
                    .when(
                        self.snapshot
                            .changes
                            .iter()
                            .any(|change| change.conflicted()),
                        |view| {
                            view.child(button("Resolve conflicts…").on_click(
                                cx.listener(|this, _, window, cx| this.open_conflicts(window, cx)),
                            ))
                        },
                    ),
            )
            })
            .when_some(self.tracked_branch_notice(cx), |root, notice| root.child(notice))
            .child(self.overlay(cx))
            .child(self.log_filter_overlay(cx))
            .child(self.tab_context_menu(window, cx))
            .child(self.commit_context_menu(cx))
            .child(self.adjacent_commit_menu(window, cx))
            .child(self.revision_context_menu(window, cx))
            .child(self.commit_confirmation(cx))
            .when(self.change_group_menu.is_some(), |view| view.child(self.change_grouping_menu(cx)))
            .when_some(self.changes_menu.as_ref(), |view, menu| view.child(self.changes_context_menu(menu, cx)))
    }
}

fn scroll_thumb(scroll: &ScrollHandle) -> Option<Bounds<Pixels>> {
    let viewport = scroll.bounds();
    let height = viewport.size.height;
    let overflow = scroll.max_offset().height;
    if overflow <= px(0.) || height <= px(16.) {
        return None;
    }
    let thumb = (height * (height / (height + overflow))).clamp(px(12.), height - px(1.));
    let fraction = (-scroll.offset().y / overflow).clamp(0., 1.);
    Some(Bounds::new(
        point(
            viewport.right() - px(8.),
            viewport.top() + (height - thumb) * fraction,
        ),
        size(px(7.), thumb),
    ))
}

fn welcome_tile(label: &'static str, image: &'static str, busy: bool) -> Stateful<Div> {
    div()
        .id(label)
        .w(px(104.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.))
        .when(busy, |view| view.opacity(0.5))
        .child(
            div()
                .size(px(54.))
                .bg(rgb(0x2a2c2e))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .child(colored_icon(image, BLUE)),
        )
        .child(div().text_center().child(label))
}

pub(crate) fn file_count(count: usize) -> String {
    format!("{count} {}", if count == 1 { "file" } else { "files" })
}

fn status_line(message: &str, error: bool) -> String {
    let cause = error
        .then(|| {
            message.lines().find(|line| {
                line.starts_with("CONFLICT")
                    || line.starts_with("fatal:")
                    || line.starts_with("error:")
            })
        })
        .flatten();
    cause
        .or_else(|| message.lines().find(|line| !line.trim().is_empty()))
        .unwrap_or_default()
        .to_owned()
}

fn file_icon_name(path: &std::path::Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    let is = |expected: &str| extension.eq_ignore_ascii_case(expected);
    if is("yml") || is("yaml") {
        let workflow = path.starts_with(".github/workflows")
            || path
                .file_stem()
                .is_some_and(|stem| stem.eq_ignore_ascii_case("action"));
        return if workflow { "file-github" } else { "file-yaml" };
    }
    let formats: &[(&[&str], &str)] = &[
        (&["md", "markdown"], "file-markdown"),
        (
            &["png", "jpg", "jpeg", "gif", "svg", "ico", "webp", "bmp"],
            "file-image",
        ),
        (&["json"], "file-json"),
        (&["xml", "iml"], "file-xml"),
        (&["html", "htm", "xhtml"], "file-html"),
        (&["css"], "file-css"),
        (&["csproj"], "file-csharp"),
    ];
    if let Some((_, name)) = formats
        .iter()
        .find(|(extensions, _)| extensions.iter().any(|ext| is(ext)))
    {
        return name;
    }
    match Language::for_path(path) {
        Some(Language::Rust) => "file-rust",
        Some(Language::JavaScript) => "file-javascript",
        Some(Language::TypeScript) => "file-typescript",
        Some(Language::Python) => "file-python",
        Some(Language::Java) => "file-java",
        Some(Language::CSharp) => "file-csharp",
        Some(Language::C) => "file-c",
        Some(Language::Cpp) => "file-cpp",
        Some(Language::Go) => "file-go",
        Some(Language::Php) => "file-php",
        Some(Language::Sql) => "file-sql",
        Some(Language::Shell) => "file-shell",
        Some(Language::PowerShell) => "file-powershell",
        Some(Language::Kotlin) => "file-kotlin",
        Some(Language::Ruby) => "file-ruby",
        Some(Language::Swift) => "file-swift",
        Some(Language::Lua) => "file-lua",
        None => "file",
    }
}

pub(crate) fn file_icon(path: &std::path::Path) -> Div {
    file_icon_image(file_icon_name(path), px(16.))
}

fn file_icon_image(name: &'static str, size: Pixels) -> Div {
    // GPUI decodes the embedded SVG on demand and shares it by asset name.
    div()
        .size(size)
        .flex_shrink_0()
        .child(img(ImageSource::Resource(Resource::Embedded(name.into()))).size(size))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn file_icons_match_paths_and_have_valid_svg_assets() {
    use std::path::Path;

    for (path, expected) in [
        ("Player.CS", "file-csharp"),
        ("setup.csx", "file-csharp"),
        ("Game.csproj", "file-csharp"),
        ("lib.rs", "file-rust"),
        ("App.jsx", "file-javascript"),
        ("App.tsx", "file-typescript"),
        ("types.pyi", "file-python"),
        ("Main.java", "file-java"),
        ("main.c", "file-c"),
        ("main.C", "file-cpp"),
        ("main.go", "file-go"),
        ("index.php", "file-php"),
        ("init.sql", "file-sql"),
        (".zshrc", "file-shell"),
        ("build.ps1", "file-powershell"),
        ("build.gradle.kts", "file-kotlin"),
        ("Gemfile", "file-ruby"),
        ("App.swift", "file-swift"),
        ("init.lua", "file-lua"),
        ("index.html", "file-html"),
        ("theme.CSS", "file-css"),
        (".github/workflows/ci.yml", "file-github"),
        ("tools/action.yaml", "file-github"),
        ("tools/config.yml", "file-yaml"),
        ("image.PNG", "file-image"),
        ("README.md", "file-markdown"),
        ("document.txt", "file"),
    ] {
        let icon = file_icon_name(Path::new(path));
        assert_eq!(icon, expected, "{path}");
        let bytes = crate::assets::Assets.load(icon).unwrap().unwrap();
        let image = resvg::usvg::Tree::from_data(&bytes, &Default::default()).unwrap();
        assert!(!image.root().children().is_empty(), "{icon}");
    }
}

// Coordinates and layer order come from Rebased TagPainter and LabelIcon.
fn reference_icon(colors: Vec<u32>, background: u32) -> impl IntoElement {
    let width = (16. + colors.len().saturating_sub(1) as f32 * 5.12).round();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let paint = |offset: f32, dot: bool, color: u32, window: &mut Window| {
                let p =
                    |x: f32, y: f32| point(bounds.left() + px(offset + x), bounds.top() + px(y));
                let outline = |mut path: PathBuilder| {
                    path.move_to(p(13.4495, 7.5001));
                    path.line_to(p(7.01028, 13.9394));
                    path.cubic_bezier_to(
                        p(6.30317, 13.9394),
                        p(6.81502, 14.1347),
                        p(6.49843, 14.1347),
                    );
                    path.line_to(p(2.06053, 9.69679));
                    path.cubic_bezier_to(
                        p(2.06053, 8.98968),
                        p(1.86527, 9.50152),
                        p(1.86527, 9.18494),
                    );
                    path.line_to(p(8.49978, 2.55035));
                    path.cubic_bezier_to(
                        p(8.92404, 2.40893),
                        p(8.61106, 2.43907),
                        p(8.76824, 2.38667),
                    );
                    path.line_to(p(12.6363, 2.93926));
                    path.cubic_bezier_to(
                        p(13.0606, 3.36352),
                        p(12.8563, 2.97069),
                        p(13.0292, 3.14354),
                    );
                    path.line_to(p(13.5909, 7.07584));
                    path.cubic_bezier_to(
                        p(13.4495, 7.5001),
                        p(13.6132, 7.23163),
                        p(13.5608, 7.38882),
                    );
                    path.close();
                    path.build()
                };
                if let Ok(path) = outline(PathBuilder::fill()) {
                    window.paint_path(path, rgb(background));
                }
                if let Ok(path) = outline(PathBuilder::stroke(px(1.))) {
                    window.paint_path(path, rgb(color));
                }
                if dot {
                    window.paint_quad(
                        fill(Bounds::new(p(9.5, 4.5), size(px(2.), px(2.))), rgb(color))
                            .corner_radii(px(1.)),
                    );
                }
            };
            for (i, color) in colors.iter().rev().enumerate() {
                paint(i as f32 * 5.12, i + 1 == colors.len(), *color, window);
                if i + 1 != colors.len() {
                    paint(
                        i as f32 * 5.12 + 5.12 - std::f32::consts::SQRT_2,
                        false,
                        background,
                        window,
                    );
                }
            }
        },
    )
    .w(px(width))
    .h(px(16.))
    .flex_shrink_0()
}

fn graph_cell(row: GraphRow, width: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let x = |lane: usize| bounds.left() + px(18. + lane as f32 * 19.);
            let mid = bounds.top() + px(ROW / 2.);
            for edge in &row.incoming {
                paint_graph_line(
                    point(x(edge.from), bounds.top()),
                    point(x(edge.to), bounds.bottom()),
                    edge,
                    ROW / 2.,
                    window,
                );
            }
            for edge in &row.arriving {
                paint_graph_line(
                    point(x(edge.from), bounds.top()),
                    point(x(edge.to), mid),
                    edge,
                    ROW / 2.,
                    window,
                );
            }
            for edge in &row.outgoing {
                paint_graph_line(
                    point(x(edge.from), mid),
                    point(x(edge.to), bounds.bottom()),
                    edge,
                    0.,
                    window,
                );
            }
            window.paint_quad(quad(
                Bounds::new(
                    point(x(row.lane) - px(4.5), mid - px(4.5)),
                    size(px(9.), px(9.)),
                ),
                px(5.),
                rgb(if row.head {
                    PANEL
                } else {
                    reference_color(row.color)
                }),
                px(if row.head { 1.5 } else { 0. }),
                rgb(reference_color(row.color)),
                BorderStyle::Solid,
            ));
        },
    )
    .w(px(width))
    .h(px(ROW))
    .flex_shrink_0()
}

fn paint_graph_line(
    from: Point<Pixels>,
    to: Point<Pixels>,
    edge: &rustgit_client::graph::Edge,
    phase: f32,
    window: &mut Window,
) {
    let mut path = PathBuilder::stroke(px(1.4));
    if edge.dotted {
        let dx = f32::from(to.x - from.x);
        let dy = f32::from(to.y - from.y);
        let length = dx.hypot(dy);
        if length == 0. {
            return;
        }
        // Rebased fits whole dashes between row centers and keeps a fixed gap.
        let whole = length * ROW / dy.abs();
        let gap = ROW / 2. - 2.;
        let dash = whole / (whole / ROW).floor().max(1.) - gap;
        let mut start = -dash / 2. - phase * length / dy.abs();
        while start < length {
            let end = (start + dash).min(length);
            if end > 0. {
                let position =
                    |at: f32| point(from.x + px(dx * at / length), from.y + px(dy * at / length));
                path.move_to(position(start.max(0.)));
                path.line_to(position(end));
            }
            start += dash + gap;
        }
    } else {
        path.move_to(from);
        path.line_to(to);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, rgb(reference_color(edge.color)));
    }
}
