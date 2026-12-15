use super::*;
use crate::modal::{Ownership, native_handle};
use rustgit_client::{
    branch_delete::{DeletedBranch, RestoreOutcome},
    commit_selection::{FileChange, Selection as CommitSelection},
    history::Cache,
    tree,
};

actions!(
    deleted_review,
    [
        Cancel,
        Restore,
        Next,
        Previous,
        First,
        Last,
        PageNext,
        PagePrevious,
        ShowDiff,
        ToggleFolder,
        FocusNext,
        FocusPrevious,
        Activate,
        SelectAll,
        ToggleSelection
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("DeletedReview")),
        KeyBinding::new("enter", Activate, Some("DeletedReview")),
        KeyBinding::new("space", Activate, Some("DeletedReviewButton")),
        KeyBinding::new("tab", FocusNext, Some("DeletedReview")),
        KeyBinding::new("shift-tab", FocusPrevious, Some("DeletedReview")),
        KeyBinding::new("alt-r", Restore, Some("DeletedReview")),
        KeyBinding::new("down", Next, Some("DeletedCommits")),
        KeyBinding::new("up", Previous, Some("DeletedCommits")),
        KeyBinding::new("home", First, Some("DeletedCommits")),
        KeyBinding::new("end", Last, Some("DeletedCommits")),
        KeyBinding::new("pagedown", PageNext, Some("DeletedCommits")),
        KeyBinding::new("pageup", PagePrevious, Some("DeletedCommits")),
        KeyBinding::new("down", Next, Some("DeletedFiles")),
        KeyBinding::new("up", Previous, Some("DeletedFiles")),
        KeyBinding::new("enter", ShowDiff, Some("DeletedFiles")),
        KeyBinding::new("space", ToggleFolder, Some("DeletedFiles")),
        KeyBinding::new("ctrl-d", ShowDiff, Some("DeletedReview")),
        KeyBinding::new("escape", Cancel, Some("DeletedDiff")),
        KeyBinding::new("f7", Next, Some("DeletedDiff")),
        KeyBinding::new("shift-f7", Previous, Some("DeletedDiff")),
        KeyBinding::new("ctrl-a", SelectAll, Some("DeletedCommits")),
        KeyBinding::new("ctrl-space", ToggleSelection, Some("DeletedCommits")),
    ]);
    for (prefix, extend, toggle) in [
        ("shift-", true, false),
        ("ctrl-", false, true),
        ("ctrl-shift-", true, true),
    ] {
        for (key, target) in [
            ("down", CommitTarget::Step(1)),
            ("up", CommitTarget::Step(-1)),
            ("home", CommitTarget::First),
            ("end", CommitTarget::Last),
            ("pagedown", CommitTarget::Step(15)),
            ("pageup", CommitTarget::Step(-15)),
        ] {
            let lead_only = toggle && !extend && matches!(target, CommitTarget::Step(_));
            cx.bind_keys([KeyBinding::new(
                &format!("{prefix}{key}"),
                CommitNavigation {
                    target,
                    extend,
                    toggle: toggle && extend,
                    lead_only,
                },
                Some("DeletedCommits"),
            )]);
        }
    }
}

struct ReviewRow {
    row: tree::Row,
    change: Option<usize>,
}

#[derive(Clone, PartialEq)]
enum CommitTarget {
    Step(isize),
    First,
    Last,
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = deleted_review, no_json)]
struct CommitNavigation {
    target: CommitTarget,
    extend: bool,
    toggle: bool,
    lead_only: bool,
}

impl Client {
    pub(super) fn branch_restore_finished(
        &mut self,
        deleted: Arc<DeletedBranch>,
        outcome: RestoreOutcome,
        cx: &mut Context<Self>,
    ) {
        self.notifications.retain(|notice| {
            !notice
                .deleted
                .as_ref()
                .is_some_and(|item| Arc::ptr_eq(item, &deleted))
        });
        self.status = outcome.message.clone();
        self.operation_feedback = Some((outcome.message.clone().into(), outcome.warning));
        self.notifications.push_back(outcome.message.into());
        while self.notifications.len() > 30 {
            self.notifications.pop_front();
        }
        self.request(Request::Refresh, cx);
    }

    pub(super) fn open_deleted_review(
        &mut self,
        deleted: Arc<DeletedBranch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.deleted_window.is_some() {
            return;
        }
        let Some(repo) = self
            .repo
            .clone()
            .filter(|repo| rustgit_client::navigation::same_path(&repo.root, &deleted.root))
        else {
            return;
        };
        self.popup = None;
        let parent = native_handle(window);
        let owner = cx.weak_entity();
        let bounds = Bounds::new(
            window.bounds().center() - point(px(520.), px(300.)),
            size(px(1040.), px(600.)),
        );
        match cx.open_window(
            options(
                "Branch Was Not Fully Merged".into(),
                bounds,
                size(px(680.), px(380.)),
            ),
            |window, cx| cx.new(|cx| DeletedReview::new(owner, repo, deleted, parent, window, cx)),
        ) {
            Ok(dialog) => self.deleted_window = Some(dialog),
            Err(error) => self.report_push_error(format!("Cannot open View Commits: {error}"), cx),
        }
    }
}

fn options(title: SharedString, bounds: Bounds<Pixels>, minimum: Size<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            appears_transparent: true,
            ..Default::default()
        }),
        window_min_size: Some(minimum),
        is_minimizable: false,
        ..Default::default()
    }
}

pub(super) struct DeletedReview {
    ownership: Option<Ownership>,
    owner: WeakEntity<Client>,
    repo: Repository,
    deleted: Arc<DeletedBranch>,
    worker: Worker,
    epoch: u64,
    epochs: [u64; KIND_COUNT],
    focus: FocusHandle,
    files_focus: FocusHandle,
    restore_focus: FocusHandle,
    cancel_focus: FocusHandle,
    history: Cache,
    loading_history: bool,
    history_error: bool,
    pending_selection: Option<(usize, bool, bool, bool)>,
    pending_end: bool,
    pending_all: bool,
    end_modifiers: (bool, bool),
    selection: CommitSelection,
    selected: Option<(usize, Commit)>,
    changes: Vec<FileChange>,
    tree: Vec<ReviewRow>,
    collapsed: HashSet<PathBuf>,
    file_cursor: usize,
    scroll: UniformListScrollHandle,
    files_scroll: UniformListScrollHandle,
    restoring: bool,
    status: String,
    error: bool,
    split: f32,
    dragging: bool,
    diff_window: Option<WindowHandle<ReviewDiff>>,
}

impl DeletedReview {
    fn new(
        owner: WeakEntity<Client>,
        repo: Repository,
        deleted: Arc<DeletedBranch>,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (worker, events) = Worker::new();
        let focus = cx.focus_handle();
        window.focus(&focus);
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
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, _| !this.restoring && this.diff_window.is_none())
                .unwrap_or(true)
        });
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| {
                    client.deleted_window = None;
                    client.nav.restore_focus = true;
                    cx.notify();
                });
            });
        })
        .detach();
        let mut result = Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            repo,
            deleted,
            worker,
            epoch: 0,
            epochs: [0; KIND_COUNT],
            focus,
            files_focus: cx.focus_handle(),
            restore_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            history: Cache::default(),
            loading_history: false,
            history_error: false,
            pending_selection: None,
            pending_end: false,
            pending_all: false,
            end_modifiers: (false, false),
            selection: CommitSelection::default(),
            selected: None,
            changes: Vec::new(),
            tree: Vec::new(),
            collapsed: HashSet::new(),
            file_cursor: 0,
            scroll: UniformListScrollHandle::new(),
            files_scroll: UniformListScrollHandle::new(),
            restoring: false,
            status: String::new(),
            error: false,
            split: 0.7,
            dragging: false,
            diff_window: None,
        };
        result.request(Request::DeletedHistory(result.deleted.clone()), cx);
        result
    }

    fn request(&mut self, request: Request, cx: &mut Context<Self>) {
        let kind = request.kind();
        let epoch = self.epoch + 1;
        if self.worker.submit(epoch, Some(self.repo.clone()), request) {
            self.epoch = epoch;
            self.epochs[kind as usize] = epoch;
            if kind == Kind::Selection {
                self.epochs[Kind::Diff as usize] = epoch;
            }
            if kind == Kind::Mutation {
                self.epochs.fill(epoch);
                self.restoring = true;
            }
            if kind == Kind::History {
                self.loading_history = true;
                self.history_error = false;
            }
            self.status = if self.restoring {
                "Restoring branch…"
            } else {
                "Loading…"
            }
            .into();
            self.error = false;
        } else {
            if kind != Kind::Mutation {
                self.epochs[kind as usize] = epoch;
                if kind == Kind::Selection {
                    self.epochs[Kind::Diff as usize] = epoch;
                }
            }
            if kind == Kind::History {
                self.loading_history = false;
                self.history_error = true;
            }
            self.status = "The Git worker is busy. Try again.".into();
            self.error = true;
        }
        cx.notify();
    }

    fn accept(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.epochs[event.kind as usize] != event.epoch {
            return;
        }
        if event.kind == Kind::History {
            self.loading_history = false;
        }
        if event.kind == Kind::Mutation {
            self.restoring = false;
        }
        self.status.clear();
        match event.result {
            Ok(Response::HistoryReset(page, more, _)) => {
                self.selection = CommitSelection::default();
                self.selected = None;
                self.changes.clear();
                self.tree.clear();
                self.history.clear();
                self.history.loaded = page.commits.len();
                self.history.has_more = more;
                self.history.insert(page);
            }
            Ok(Response::History(pages, loaded, more)) => {
                self.history.loaded = loaded;
                self.history.has_more = more;
                for page in pages {
                    self.history.insert(page);
                }
            }
            Ok(Response::SelectedChanges(changes)) => {
                self.changes = changes;
                self.collapsed.clear();
                self.rebuild_tree();
                self.file_cursor = self
                    .tree
                    .iter()
                    .position(|row| !row.row.folder)
                    .unwrap_or(0);
            }
            Ok(Response::Diff(document)) => {
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!(
                        "DELETED_DIFF preview={:?}",
                        document.patch.chars().take(1024).collect::<String>()
                    );
                }
                if let Some(dialog) = self.diff_window {
                    let _ = dialog.update(cx, |dialog, _, cx| {
                        dialog.status.clear();
                        dialog.view.update(cx, |view, cx| {
                            view.set_document(
                                document,
                                dialog.title.clone(),
                                std::path::Path::new(dialog.title.as_ref()),
                                cx,
                            )
                        });
                        cx.notify();
                    });
                }
            }
            Ok(Response::BranchRestored(deleted, outcome)) => {
                let _ = self.owner.update(cx, |client, cx| {
                    client.branch_restore_finished(deleted, outcome, cx)
                });
                window.remove_window();
                return;
            }
            Err(error) => {
                self.error = true;
                self.status = error.to_string();
                if event.kind == Kind::History {
                    self.history_error = true;
                }
                if event.kind == Kind::Diff
                    && let Some(dialog) = self.diff_window
                {
                    let message = self.status.clone();
                    let _ = dialog.update(cx, |dialog, _, cx| {
                        dialog.status = message;
                        cx.notify();
                    });
                }
            }
            _ => {}
        }
        if !self.history_error && !self.restoring && event.kind == Kind::History {
            if self.pending_end {
                if self.history.has_more {
                    self.request(Request::More(self.history.loaded), cx);
                } else {
                    self.pending_end = false;
                    if self.pending_all {
                        self.pending_all = false;
                        self.select_all(cx);
                    } else {
                        self.choose_with(
                            self.history.loaded.saturating_sub(1),
                            self.end_modifiers.0,
                            self.end_modifiers.1,
                            false,
                            cx,
                        );
                    }
                }
            } else if let Some((index, extend, toggle, lead_only)) = self.pending_selection.take() {
                self.choose_with(index, extend, toggle, lead_only, cx);
            }
        }
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!(
                "DELETED_REVIEW kind={:?} loaded={} more={} pages={} bytes={} selected={:?} files={:?} error={} status={:?}",
                event.kind,
                self.history.loaded,
                self.history.has_more,
                self.history.page_count(),
                self.history.retained_bytes(),
                self.selected.as_ref().map(|(_, commit)| &commit.subject),
                self.changes
                    .iter()
                    .map(|change| change.path())
                    .collect::<Vec<_>>(),
                self.error,
                self.status
            );
        }
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() && event.kind == Kind::Selection
        {
            rustgit_client::diagnostic!(
                "DELETED_SELECTION count={} ranges={:?} changes={:?}",
                self.selection.len(),
                self.selection.ranges(),
                self.changes
                    .iter()
                    .map(|change| (change.path(), change.kind() as char))
                    .collect::<Vec<_>>()
            );
        }
        cx.notify();
    }

    fn choose_with(
        &mut self,
        index: usize,
        extend: bool,
        toggle: bool,
        lead_only: bool,
        cx: &mut Context<Self>,
    ) {
        if self.restoring {
            return;
        }
        self.pending_end = false;
        self.pending_all = false;
        let Some((commit, _)) = self.history.get(index) else {
            self.pending_selection = Some((index, extend, toggle, lead_only));
            if !self.loading_history && index < self.history.loaded {
                self.request(
                    Request::HistoryPages(vec![index / LOG_PAGE_SIZE * LOG_PAGE_SIZE]),
                    cx,
                );
            } else if !self.loading_history && self.history.has_more {
                self.request(Request::More(self.history.loaded), cx);
            } else if !self.loading_history {
                self.pending_selection = None;
            }
            return;
        };
        let commit = commit.clone();
        self.selected = Some((index, commit.clone()));
        self.pending_end = false;
        self.pending_all = false;
        if lead_only {
            self.selection.cursor = Some(index);
            self.scroll.scroll_to_item(index, ScrollStrategy::Center);
            cx.notify();
            return;
        }
        self.selection.choose(index, extend, toggle);
        self.changes.clear();
        self.tree.clear();
        self.file_cursor = 0;
        self.scroll.scroll_to_item(index, ScrollStrategy::Center);
        self.request(
            Request::SelectedCommitChanges(self.selection.ranges().to_vec()),
            cx,
        );
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection.all(self.history.loaded);
        self.changes.clear();
        self.tree.clear();
        self.request(
            Request::SelectedCommitChanges(self.selection.ranges().to_vec()),
            cx,
        );
        if self.history.loaded > 0 {
            self.choose_with(self.history.loaded - 1, false, false, true, cx);
        }
    }

    fn rebuild_tree(&mut self) {
        let mut files = std::collections::BTreeMap::<PathBuf, Vec<usize>>::new();
        for (index, change) in self.changes.iter().enumerate() {
            files
                .entry(change.path().to_owned())
                .or_default()
                .push(index);
        }
        let paths: Vec<_> = files.keys().cloned().collect();
        self.tree = tree::rows(&paths, &self.collapsed)
            .into_iter()
            .flat_map(|row| {
                if row.folder {
                    vec![ReviewRow { row, change: None }]
                } else {
                    files[&row.path]
                        .iter()
                        .map(|index| ReviewRow {
                            row: row.clone(),
                            change: Some(*index),
                        })
                        .collect()
                }
            })
            .collect();
    }

    fn move_selection(
        &mut self,
        delta: isize,
        extend: bool,
        toggle: bool,
        lead_only: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.restoring {
            return;
        }
        if self.files_focus.is_focused(window) {
            self.file_cursor = self
                .file_cursor
                .saturating_add_signed(delta)
                .min(self.tree.len().saturating_sub(1));
            self.files_scroll
                .scroll_to_item(self.file_cursor, ScrollStrategy::Center);
            cx.notify();
            return;
        }
        let index = self.selection.cursor.unwrap_or(0);
        let target = if self.selection.cursor.is_none() {
            0
        } else {
            index
                .saturating_add_signed(delta)
                .min(self.history.loaded.saturating_sub(1))
        };
        if delta > 0 && target == index && self.history.has_more && !self.loading_history {
            self.pending_selection = Some((index + 1, extend, toggle, lead_only));
            self.request(Request::More(self.history.loaded), cx);
        } else {
            self.choose_with(target, extend, toggle, lead_only, cx);
        }
    }

    fn end_selection(&mut self, extend: bool, toggle: bool, cx: &mut Context<Self>) {
        if self.history.has_more {
            self.pending_end = true;
            self.pending_all = false;
            self.end_modifiers = (extend, toggle);
            if !self.loading_history {
                self.request(Request::More(self.history.loaded), cx);
            }
        } else {
            self.choose_with(
                self.history.loaded.saturating_sub(1),
                extend,
                toggle,
                false,
                cx,
            );
        }
    }

    fn toggle_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.tree.get(self.file_cursor).filter(|row| row.row.folder) {
            let path = row.row.path.clone();
            if !self.collapsed.remove(&path) {
                self.collapsed.insert(path.clone());
            }
            self.rebuild_tree();
            self.file_cursor = self
                .tree
                .iter()
                .position(|row| row.row.path == path)
                .unwrap_or(0);
            cx.notify();
        }
    }

    fn open_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restoring || self.diff_window.is_some() {
            return;
        }
        let Some(row) = self.tree.get(self.file_cursor) else {
            return;
        };
        if row.row.folder {
            self.toggle_folder(cx);
            return;
        }
        let Some(change) = row
            .change
            .and_then(|index| self.changes.get(index))
            .cloned()
        else {
            return;
        };
        let title: SharedString = row.row.path.to_string_lossy().into_owned().into();
        let owner = cx.weak_entity();
        let parent = native_handle(window);
        let bounds = Bounds::new(
            window.bounds().center() - point(px(620.), px(350.)),
            size(px(1240.), px(700.)),
        );
        match cx.open_window(
            options(
                format!("Diff: {title}").into(),
                bounds,
                size(px(800.), px(440.)),
            ),
            |window, cx| cx.new(|cx| ReviewDiff::new(owner, title, parent, window, cx)),
        ) {
            Ok(dialog) => {
                self.diff_window = Some(dialog);
                self.request(Request::SelectedChangeDiff(Arc::new(change)), cx);
            }
            Err(error) => {
                self.status = format!("Cannot open the diff: {error}");
                self.error = true;
            }
        }
    }

    fn close(&self, window: &mut Window) {
        if !self.restoring && self.diff_window.is_none() {
            window.remove_window();
        }
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        if !self.restoring && self.diff_window.is_none() {
            self.request(Request::RestoreBranch(self.deleted.clone()), cx);
        }
    }

    fn traverse(&self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let controls = [
            &self.focus,
            &self.files_focus,
            &self.restore_focus,
            &self.cancel_focus,
        ];
        let index = controls
            .iter()
            .position(|control| control.is_focused(window))
            .unwrap_or(0);
        let next = (index as isize + delta).rem_euclid(4) as usize;
        window.focus(controls[next]);
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!("DELETED_FOCUS index={next}");
        }
        cx.notify();
    }
}

impl Render for DeletedReview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size().width;
        let count = self.history.loaded + usize::from(self.history.has_more);
        div().size_full().relative().flex().flex_col().bg(rgb(CHROME)).text_color(rgb(TEXT)).font_family("Inter").text_size(px(13.))
            .key_context("DeletedReview")
            .on_action(cx.listener(|this, _: &Cancel, window, _| this.close(window)))
            .on_action(cx.listener(|this, _: &Restore, _, cx| this.restore(cx)))
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| this.traverse(1, window, cx)))
            .on_action(cx.listener(|this, _: &FocusPrevious, window, cx| this.traverse(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Activate, window, cx| {if this.restore_focus.is_focused(window) {this.restore(cx);} else if this.files_focus.is_focused(window) {this.open_diff(window,cx);} else {this.close(window);}}))
            .on_action(cx.listener(|this, _: &Next, window, cx| this.move_selection(1,false,false,false,window,cx)))
            .on_action(cx.listener(|this, _: &Previous, window, cx| this.move_selection(-1,false,false,false,window,cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.choose_with(0,false,false,false,cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.end_selection(false,false,cx)))
            .on_action(cx.listener(|this, action: &CommitNavigation, window, cx| match action.target {CommitTarget::Step(delta)=>this.move_selection(delta,action.extend,action.toggle,action.lead_only,window,cx),CommitTarget::First=>this.choose_with(0,action.extend,action.toggle,false,cx),CommitTarget::Last=>this.end_selection(action.extend,action.toggle,cx)}))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {if this.history.has_more {this.pending_end=true;this.pending_all=true;if !this.loading_history {this.request(Request::More(this.history.loaded),cx);}} else {this.select_all(cx);}}))
            .on_action(cx.listener(|this, _: &ToggleSelection, _, cx| {if let Some(index)=this.selection.cursor {this.choose_with(index,false,true,false,cx);}}))
            .on_action(cx.listener(|this, _: &PageNext, window, cx| this.move_selection(15,false,false,false,window,cx)))
            .on_action(cx.listener(|this, _: &PagePrevious, window, cx| this.move_selection(-15,false,false,false,window,cx)))
            .on_action(cx.listener(|this, _: &ShowDiff, window, cx| this.open_diff(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleFolder, _, cx| this.toggle_folder(cx)))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {if this.dragging {this.split = (f32::from(event.position.x) / f32::from(viewport)).clamp(0.25, 0.8); cx.notify();}}))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .child(crate::modal::drag_region())
            .child(div().h(px(40.)).flex_shrink_0().px(px(16.)).flex().items_center().child("Branch Was Not Fully Merged"))
            .child(div().px(px(16.)).pb(px(14.)).child(format!("The branch {} was not fully merged to {}.\nBelow is the list of unmerged commits.", self.deleted.name, self.deleted.base_label().unwrap_or("HEAD"))))
            .child(div().px(px(16.)).flex_1().min_h_0().flex()
                .child(div().w(relative(self.split)).min_w_0().h_full().flex().flex_col().border_1().border_color(rgb(BORDER)).track_focus(&self.focus).key_context("DeletedCommits")
                    .child(div().h(px(28.)).flex_shrink_0().flex().bg(rgb(CHROME)).child(cell("Hash".into(), Some(80.))).child(cell("Subject".into(), None)).child(cell("Author".into(), Some(110.))).child(cell("Date".into(), Some(130.))))
                    .child(crate::scrollbar::list_view(uniform_list("deleted-commits", count, cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                        this.history.touch_range(range.clone());
                        if !this.loading_history && !this.history_error && !this.restoring {
                            let end = range.end.min(this.history.loaded);
                            let offsets: Vec<_> = if end > range.start {(range.start / LOG_PAGE_SIZE..=(end-1)/LOG_PAGE_SIZE).map(|page| page*LOG_PAGE_SIZE).filter(|offset| !this.history.contains_page(*offset)).take(3).collect()} else {Vec::new()};
                            if !offsets.is_empty() {this.loading_history = true; cx.defer_in(window, move |this, _, cx| this.request(Request::HistoryPages(offsets), cx));}
                            else if range.end > this.history.loaded && this.history.has_more {this.loading_history = true; cx.defer_in(window, |this, _, cx| this.request(Request::More(this.history.loaded), cx));}
                        }
                        range.map(|index| {
                            let commit = this.history.get(index).map(|(commit, _)| commit);
                            div().id(index).w_full().h(px(24.)).flex().items_center().bg(rgb(if this.selection.contains(index) {SELECTED} else if index.is_multiple_of(2) {PANEL} else {0x1e1f22}))
                                .when_some(commit, |view, commit| view.child(cell(commit.id[..8.min(commit.id.len())].to_owned(), Some(80.))).child(cell(commit.subject.clone(), None)).child(cell(commit.author.clone(), Some(110.))).child(cell(commit.date.clone(), Some(130.))))
                                .when(commit.is_none(), |view| view.child("Loading…"))
                                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {window.focus(&this.focus);let m=event.modifiers();this.choose_with(index,m.shift,m.control,false,cx);})).into_any_element()
                        }).collect()
                    })), &self.scroll)))
                .child(div().id("deleted-splitter").w(px(5.)).h_full().flex_shrink_0().cursor(CursorStyle::ResizeLeftRight).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = true)))
                .child(div().flex_1().min_w_0().h_full().flex().flex_col().border_1().border_color(rgb(BORDER)).track_focus(&self.files_focus).key_context("DeletedFiles")
                    .child(div().h(px(28.)).flex_shrink_0().px(px(8.)).flex().items_center().gap(px(6.)).child(tool("diff", "Show Diff (Ctrl+D)").on_click(cx.listener(|this, _, window, cx| this.open_diff(window, cx)))).child(format!("{} files", self.changes.len())))
                    .child(crate::scrollbar::list_view(uniform_list("deleted-files", self.tree.len(), cx.processor(|this, range: std::ops::Range<usize>, _, cx| range.map(|index| {
                        let entry = &this.tree[index];let row=&entry.row;
                        div().id(index).w_full().h(px(24.)).pl(px(8.+14.*row.depth as f32)).flex().items_center().gap(px(5.)).bg(rgb(if this.file_cursor == index {SELECTED} else {PANEL}))
                            .child(if row.folder {icon("folder")} else {file_icon(&row.path)}).child(div().text_color(rgb(match entry.change.map(|i| this.changes[i].kind()) {Some(b'A')=>0x6aab73,Some(b'D')=>MUTED,Some(_)=>BLUE,None=>TEXT})).child(row.label.clone()))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {window.focus(&this.files_focus); this.file_cursor=index; if event.click_count()==2 {this.open_diff(window,cx);} cx.notify();})).into_any_element()
                    }).collect())), &self.files_scroll))))
            .child(div().h(px(30.)).flex_shrink_0().px(px(16.)).flex().items_center().text_color(rgb(if self.error {0xe98b88} else {MUTED})).child(self.status.clone()).when(self.history_error, |view| view.child(button("Retry").on_click(cx.listener(|this, _, _, cx| this.request(Request::DeletedHistory(this.deleted.clone()), cx))))))
            .child(div().h(px(50.)).flex_shrink_0().px(px(16.)).flex().items_center().child(button("Restore").track_focus(&self.restore_focus).key_context("DeletedReviewButton").when(self.restore_focus.is_focused(window), |view| view.border_color(rgb(0x548af7))).opacity(if self.restoring {0.4} else {1.}).on_click(cx.listener(|this, _, _, cx| this.restore(cx)))).child(div().flex_1()).child(button("Cancel").track_focus(&self.cancel_focus).key_context("DeletedReviewButton").when(self.cancel_focus.is_focused(window), |view| view.border_color(rgb(0x548af7))).bg(rgb(0x2f5eb9)).on_click(cx.listener(|this, _, window, _| this.close(window)))))
    }
}

fn cell(text: String, width: Option<f32>) -> Div {
    div()
        .px(px(7.))
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .when_some(width, |view, width| view.w(px(width)).flex_shrink_0())
        .when(width.is_none(), |view| view.flex_1())
        .child(text)
}

struct ReviewDiff {
    ownership: Option<Ownership>,
    owner: WeakEntity<DeletedReview>,
    focus: FocusHandle,
    view: Entity<crate::diff_view::DiffView>,
    title: SharedString,
    status: String,
}

impl ReviewDiff {
    fn new(
        owner: WeakEntity<DeletedReview>,
        title: SharedString,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |review, cx| {
                    review.diff_window = None;
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            focus,
            view: cx.new(crate::diff_view::DiffView::new),
            title,
            status: "Loading…".into(),
        }
    }
}

impl Render for ReviewDiff {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("DeletedDiff")
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, _, cx| {
                this.view.update(cx, |view, cx| view.navigate(1, cx))
            }))
            .on_action(cx.listener(|this, _: &Previous, _, cx| {
                this.view.update(cx, |view, cx| view.navigate(-1, cx))
            }))
            .child(crate::modal::drag_region())
            .child(
                div()
                    .h(px(40.))
                    .flex_shrink_0()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .child(self.title.clone()),
            )
            .child(div().flex_1().min_h_0().child(self.view.clone()))
            .when(!self.status.is_empty(), |view| {
                view.child(div().px(px(16.)).py(px(8.)).child(self.status.clone()))
            })
    }
}
