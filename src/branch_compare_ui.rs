use super::*;
use rustgit_client::{
    branch_compare::{
        ComparisonNode, ComparisonRow, ComparisonTree, FileChange, Plan, Preferences,
        selected_files,
    },
    commit_selection::Selection as FileSelection,
    persistence::Pending,
};

actions!(
    branch_comparison,
    [
        Next,
        Previous,
        First,
        Last,
        Expand,
        Collapse,
        ShowDiff,
        NextDiff,
        PreviousDiff,
        Swap,
        Close,
        Escape,
        SelectAll,
        ToggleSelection,
        NextFile,
        PreviousFile,
        GetFromBranch,
        ContextMenu,
        MenuNext,
        MenuPrevious,
        MenuAccept,
        MenuCancel
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", Next, Some("ComparisonFiles")),
        KeyBinding::new("up", Previous, Some("ComparisonFiles")),
        KeyBinding::new("home", First, Some("ComparisonFiles")),
        KeyBinding::new("end", Last, Some("ComparisonFiles")),
        KeyBinding::new("right", Expand, Some("ComparisonFiles")),
        KeyBinding::new("left", Collapse, Some("ComparisonFiles")),
        KeyBinding::new("ctrl-a", SelectAll, Some("ComparisonFiles")),
        KeyBinding::new("ctrl-space", ToggleSelection, Some("ComparisonFiles")),
        KeyBinding::new("shift-f10", ContextMenu, Some("ComparisonFiles")),
        KeyBinding::new("menu", ContextMenu, Some("ComparisonFiles")),
        KeyBinding::new("down", MenuNext, Some("ComparisonMenu")),
        KeyBinding::new("up", MenuPrevious, Some("ComparisonMenu")),
        KeyBinding::new("enter", MenuAccept, Some("ComparisonMenu")),
        KeyBinding::new("escape", MenuCancel, Some("ComparisonMenu")),
        KeyBinding::new(
            "alt-shift-right",
            NextFile,
            Some("ComparisonFiles || BranchComparison"),
        ),
        KeyBinding::new(
            "alt-shift-left",
            PreviousFile,
            Some("ComparisonFiles || BranchComparison"),
        ),
        KeyBinding::new("enter", ShowDiff, Some("ComparisonFiles")),
        KeyBinding::new(
            "ctrl-d",
            ShowDiff,
            Some("ComparisonFiles || BranchComparison"),
        ),
        KeyBinding::new("f7", NextDiff, Some("ComparisonFiles || BranchComparison")),
        KeyBinding::new(
            "shift-f7",
            PreviousDiff,
            Some("ComparisonFiles || BranchComparison"),
        ),
        KeyBinding::new(
            "ctrl-f4",
            Close,
            Some("ComparisonFiles || BranchComparison"),
        ),
        KeyBinding::new(
            "escape",
            Escape,
            Some("ComparisonFiles || BranchComparison"),
        ),
    ]);
    for (prefix, extend, toggle, lead_only) in [
        ("shift-", true, false, false),
        ("ctrl-", false, false, true),
        ("ctrl-shift-", true, true, false),
    ] {
        for (key, target) in [
            ("down", FileTarget::Step(1)),
            ("up", FileTarget::Step(-1)),
            ("home", FileTarget::First),
            ("end", FileTarget::Last),
        ] {
            cx.bind_keys([KeyBinding::new(
                &format!("{prefix}{key}"),
                FileNavigation {
                    target,
                    extend,
                    toggle,
                    lead_only,
                },
                Some("ComparisonFiles"),
            )]);
        }
    }
}

#[derive(Clone, PartialEq)]
enum FileTarget {
    Step(isize),
    First,
    Last,
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = branch_comparison, no_json)]
struct FileNavigation {
    target: FileTarget,
    extend: bool,
    toggle: bool,
    lead_only: bool,
}

impl Client {
    pub(super) fn open_working_comparison(
        &mut self,
        branch: rustgit_client::navigation::Branch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.flush_comparison(cx) {
            return;
        }
        let Some(repo) = self.repo.clone() else {
            return;
        };
        if let Some(previous) = &self.comparison {
            previous.update(cx, |view, cx| view.release_preview(cx));
        }
        self.popup = None;
        self.nav.restore_focus = false;
        let owner = cx.weak_entity();
        self.comparison =
            Some(cx.new(|cx| {
                WorkingComparison::new(owner, repo, branch, self.watch_target.clone(), cx)
            }));
        if let Some(view) = &self.comparison {
            let focus = view.read(cx).focus.clone();
            window.focus(&focus);
        }
        self.leave_file_preview(cx);
        self.diff_open = false;
        self.diff.update(cx, |view, cx| view.clear(cx));
        self.working_diff = None;
        self.nav.preview = None;
        self.nav.preview_path = None;
        self.revisions.hide();
        self.comparison_tools_open = true;
        self.comparison_active = false;
        self.comparison_editor_open = false;
        cx.notify();
    }
    pub(super) fn flush_comparison(&mut self, cx: &mut Context<Self>) -> bool {
        self.comparison
            .as_ref()
            .is_none_or(|view| view.update(cx, |view, cx| view.flush(cx)))
    }
    pub(super) fn close_working_comparison(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_comparison(cx) {
            return;
        }
        if let Some(comparison) = &self.comparison {
            comparison.update(cx, |view, cx| view.release_preview(cx));
        }
        self.comparison = None;
        self.comparison_active = false;
        self.comparison_tools_open = false;
        self.comparison_editor_open = false;
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("COMPARISON_CLOSED");
        }
        window.focus(&self.focus);
        cx.notify();
    }
    pub(super) fn close_working_comparison_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = std::mem::take(&mut self.comparison_active);
        self.comparison_editor_open = false;
        if active {
            self.revisions.hide();
            self.comparison_tools_open = true;
        }
        if let Some(comparison) = &self.comparison {
            let focus = comparison.read(cx).file_focus();
            comparison.update(cx, |view, cx| view.release_preview(cx));
            if active {
                window.focus(&focus);
            }
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("COMPARISON_EDITOR closed");
        }
        cx.notify();
    }
}

#[derive(Default)]
struct VisibleTree {
    tree: ComparisonTree,
    indices: Vec<usize>,
}

impl VisibleTree {
    fn len(&self) -> usize {
        self.indices.len()
    }
    fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
    fn iter(&self) -> impl DoubleEndedIterator<Item = &ComparisonRow> + ExactSizeIterator {
        self.indices.iter().map(|&index| &self.tree.rows[index])
    }
    fn get(&self, index: usize) -> Option<&ComparisonRow> {
        self.indices.get(index).map(|&index| &self.tree.rows[index])
    }
    fn folder(&self, row: &ComparisonRow) -> Option<&(PathBuf, String)> {
        match row.node {
            ComparisonNode::Folder(id) => Some(&self.tree.folders[id]),
            ComparisonNode::File(_) => None,
        }
    }
    fn rebuild(&mut self, collapsed: &HashSet<PathBuf>) {
        self.indices.clear();
        let mut index = 0;
        while let Some(row) = self.tree.rows.get(index) {
            self.indices.push(index);
            let hidden = self.folder(row).is_some_and(|(path, _)| {
                path.ancestors()
                    .any(|ancestor| collapsed.contains(ancestor))
            });
            index = if hidden { row.end } else { index + 1 };
        }
    }
}

impl std::ops::Index<usize> for VisibleTree {
    type Output = ComparisonRow;
    fn index(&self, index: usize) -> &Self::Output {
        &self.tree.rows[self.indices[index]]
    }
}

pub(super) struct WorkingComparison {
    owner: Option<WeakEntity<Client>>,
    repo: Repository,
    branch: rustgit_client::navigation::Branch,
    worker: Worker,
    epochs: [u64; KIND_COUNT],
    epoch: u64,
    plan: Option<Arc<Plan>>,
    changes: Vec<FileChange>,
    rows: VisibleTree,
    cursor: usize,
    selection: FileSelection,
    selected_files: Vec<usize>,
    preview_change: Option<usize>,
    collapsed: HashSet<PathBuf>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    diff_focus: FocusHandle,
    diff: Entity<crate::diff_view::DiffView>,
    editor: Entity<ComparisonEditor>,
    status: String,
    error: bool,
    loading: bool,
    preview_requested: bool,
    preview_loading: bool,
    preview_dirty: bool,
    refreshing_preview: bool,
    preview_stamp: Option<rustgit_client::branch_compare::Stamp>,
    parked_preview: Option<(usize, bool, (Point<Pixels>, usize))>,
    watch_target: Option<watch::Target>,
    preferences: Arc<Preferences>,
    preferences_loaded: bool,
    preferences_error: Option<String>,
    pending: Arc<Pending<Preferences>>,
    save_task: Option<Task<()>>,
    menu_position: Option<Point<Pixels>>,
    menu_cursor: usize,
    menu_focus: FocusHandle,
}

impl WorkingComparison {
    fn open_context(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = self
            .owner
            .as_ref()
            .and_then(|owner| owner.upgrade())
            .map_or(300., |owner| owner.read(cx).left_width);
        self.menu_position = Some(point(
            px(f32::from(position.x).clamp(0., (width - 225.).max(0.))),
            px(f32::from(position.y).clamp(
                0.,
                (f32::from(window.viewport_size().height) - 160.).max(0.),
            )),
        ));
        self.menu_cursor = 0;
        window.focus(&self.menu_focus);
        cx.notify();
    }
    fn accept_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_position = None;
        window.focus(&self.focus);
        if self.menu_cursor == 0 {
            self.open_diff(window, cx);
        } else {
            self.get_from_branch(window, cx);
        }
        cx.notify();
    }
    fn context_menu(&self, position: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("comparison-context-menu")
            .absolute()
            .left(position.x)
            .top(position.y)
            .w(px(220.))
            .p(px(5.))
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(7.))
            .shadow_lg()
            .occlude()
            .key_context("ComparisonMenu")
            .track_focus(&self.menu_focus)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu_position = None;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &MenuNext, _, cx| {
                this.menu_cursor =
                    usize::from(!this.selected_files.is_empty() && this.menu_cursor == 0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &MenuPrevious, _, cx| {
                this.menu_cursor =
                    usize::from(!this.selected_files.is_empty() && this.menu_cursor == 0);
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &MenuAccept, window, cx| this.accept_context(window, cx)),
            )
            .on_action(cx.listener(|this, _: &MenuCancel, window, cx| {
                this.menu_position = None;
                window.focus(&this.focus);
                cx.notify();
            }))
            .children(
                [("Show Diff", 0usize), ("Get from Branch", 1)].map(|(label, index)| {
                    div()
                        .id(index)
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(4.))
                        .bg(rgb(if self.menu_cursor == index {
                            SELECTED
                        } else {
                            CHROME
                        }))
                        .opacity(if index == 1 && self.selected_files.is_empty() {
                            0.4
                        } else {
                            1.
                        })
                        .child(label)
                        .on_mouse_move(cx.listener(move |this, _, _, cx| {
                            this.menu_cursor = index;
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.menu_cursor = index;
                            this.accept_context(window, cx);
                        }))
                }),
            )
            .into_any_element()
    }
    fn get_from_branch(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.selected_files.is_empty() {
            return;
        }
        let (Some(plan), Some(owner)) = (self.plan.clone(), self.owner.clone()) else {
            return;
        };
        let changes = self
            .selected_files
            .iter()
            .map(|index| self.changes[*index].clone())
            .collect();
        let focus = self.focus.clone();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |client, cx| {
                client.start_comparison_get(plan, changes, focus, window, cx)
            });
        });
    }

    pub(super) fn after_get(
        &mut self,
        comparison: rustgit_client::branch_compare::Comparison,
        cx: &mut Context<Self>,
    ) {
        let open = self.preview_requested;
        let selected: HashSet<_> = self
            .selected_files
            .iter()
            .map(|index| {
                self.changes[*index]
                    .path(self.preferences.swapped)
                    .to_owned()
            })
            .collect();
        let preview = self.preview_change.map(|index| {
            self.changes[index]
                .path(self.preferences.swapped)
                .to_owned()
        });
        self.release_preview(cx);
        self.rows = VisibleTree::default();
        self.selection = FileSelection::default();
        self.selected_files.clear();
        self.preview_change = None;
        self.plan = Some(Arc::new(comparison.plan));
        self.changes = comparison.changes;
        self.rows.tree = ComparisonTree::new(&self.changes, self.preferences.swapped);
        self.loading = false;
        self.error = false;
        self.rebuild();
        let mut surviving: Vec<_> = self
            .changes
            .iter()
            .enumerate()
            .filter_map(|(index, change)| {
                selected
                    .contains(change.path(self.preferences.swapped))
                    .then_some(index)
            })
            .collect();
        if surviving.is_empty()
            && let Some(first) = self.rows.tree.file_order.first()
        {
            surviving.push(*first);
        }
        let lead = preview.and_then(|path| {
            self.changes
                .iter()
                .position(|change| change.path(self.preferences.swapped) == path)
        });
        self.preview_change = lead;
        self.restore_files(&surviving, lead);
        self.status = if self.changes.is_empty() {
            "No differences".into()
        } else {
            format!("{} files", self.changes.len())
        };
        self.preview_requested = open;
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!("COMPARISON_GET reloaded files={}", self.changes.len());
        }
        if open && self.has_diff_target() {
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| this.load_diff(cx));
            });
        }
        cx.notify();
    }
    fn new(
        owner: WeakEntity<Client>,
        repo: Repository,
        branch: rustgit_client::navigation::Branch,
        watch_target: Option<watch::Target>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (worker, events) = Worker::new();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update(cx, |this, cx| this.accept(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let preferences = Arc::new(Preferences::default());
        let diff = cx.new(crate::diff_view::DiffView::new);
        let diff_focus = cx.focus_handle();
        let comparison = cx.weak_entity();
        let editor = cx.new(|_| ComparisonEditor {
            owner: comparison,
            focus: diff_focus.clone(),
            diff: diff.clone(),
        });
        let mut view = Self {
            owner: Some(owner),
            repo,
            branch: branch.clone(),
            worker,
            epochs: [0; KIND_COUNT],
            epoch: 0,
            plan: None,
            changes: Vec::new(),
            rows: VisibleTree::default(),
            cursor: 0,
            selection: FileSelection::default(),
            selected_files: Vec::new(),
            preview_change: None,
            collapsed: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            diff_focus,
            diff,
            editor,
            status: "Loading…".into(),
            error: false,
            loading: true,
            preview_requested: true,
            preview_loading: false,
            preview_dirty: false,
            refreshing_preview: false,
            preview_stamp: None,
            parked_preview: None,
            watch_target,
            pending: Arc::new(Pending::new(preferences.clone())),
            preferences,
            preferences_loaded: false,
            preferences_error: None,
            save_task: None,
            menu_position: None,
            menu_cursor: 0,
            menu_focus: cx.focus_handle(),
        };
        view.request(Request::CompareWorkingTree(branch), cx);
        view
    }
    pub(super) fn title(&self) -> SharedString {
        format!(
            "Changes Between {} and Current Working Tree",
            self.branch.name
        )
        .into()
    }
    pub(super) fn file_focus(&self) -> FocusHandle {
        self.focus.clone()
    }
    pub(super) fn editor_focus(&self) -> FocusHandle {
        self.diff_focus.clone()
    }
    pub(super) fn editor_title(&self) -> SharedString {
        self.preview_change
            .map(|index| self.changes[index].path(self.preferences.swapped))
            .map_or_else(
                || "Changes".into(),
                |path| {
                    format!(
                        "Changes: {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )
                    .into()
                },
            )
    }
    fn request(&mut self, request: Request, cx: &mut Context<Self>) {
        let kind = request.kind();
        if kind == Kind::Diff {
            self.preview_stamp = None;
            self.preview_loading = true;
            self.preview_dirty = false;
            self.refreshing_preview = false;
        }
        let epoch = self.epoch + 1;
        if self.worker.submit(epoch, Some(self.repo.clone()), request) {
            self.epoch = epoch;
            self.epochs[kind as usize] = epoch;
            if kind == Kind::Selection {
                self.epochs[Kind::Diff as usize] = epoch;
                self.loading = true;
            }
            self.status = "Loading…".into();
            self.error = false;
            self.diff.update(cx, |diff, cx| diff.clear(cx));
        } else {
            self.preview_loading = false;
            self.status = "The Git worker is busy. Try again.".into();
            self.error = true;
            self.epoch = epoch;
            self.worker.cancel_diff(epoch);
            self.epochs[Kind::Diff as usize] = epoch;
            self.diff.update(cx, |view, cx| view.clear(cx));
        }
        cx.notify();
    }
    fn accept(&mut self, event: Event, cx: &mut Context<Self>) {
        if self.epochs[event.kind as usize] != event.epoch {
            return;
        }
        match event.result {
            Ok(Response::WorkingComparison(comparison, preferences, tree)) => {
                self.loading = false;
                self.plan = Some(Arc::new(comparison.plan));
                self.changes = comparison.changes;
                self.preferences = Arc::new(preferences);
                self.pending = Arc::new(Pending::new(self.preferences.clone()));
                self.preferences_loaded = true;
                self.rows = VisibleTree {
                    tree,
                    indices: Vec::new(),
                };
                self.selection = FileSelection::default();
                self.rebuild();
                self.cursor = self
                    .rows
                    .iter()
                    .position(|row| row.change().is_some())
                    .unwrap_or(0);
                if !self.rows.is_empty() {
                    self.selection.choose(self.cursor, false, false);
                }
                self.update_selection();
                self.status = if self.changes.is_empty() {
                    "No differences".into()
                } else {
                    format!("{} files", self.changes.len())
                };
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!(
                        "COMPARISON source={:?} revision={} swapped={} files={:?}",
                        self.branch.reference,
                        self.plan.as_ref().unwrap().revision,
                        self.preferences.swapped,
                        self.changes
                            .iter()
                            .map(|change| change.path(self.preferences.swapped))
                            .collect::<Vec<_>>()
                    );
                }
                if self.preview_requested {
                    self.show_diff(cx);
                }
            }
            Ok(Response::ComparisonDiff(document, stamp)) => {
                self.preview_loading = false;
                self.preview_stamp = Some(stamp);
                self.error = false;
                let Some(document) = document else {
                    self.trace_refresh(false, cx);
                    if self.preview_dirty {
                        self.refresh_preview(cx);
                    }
                    return;
                };
                self.status = if document.images.is_some() {
                    "Image comparison".into()
                } else {
                    format!("{} differences", document.changes.len())
                };
                self.error = false;
                let title = self
                    .preview_change
                    .map(|index| {
                        self.changes[index]
                            .path(self.preferences.swapped)
                            .to_string_lossy()
                            .into_owned()
                    })
                    .unwrap_or_default();
                let plan = self.plan.as_ref().expect("comparison plan");
                let change = self.preview_change.map(|index| &self.changes[index]);
                let working_path = change
                    .and_then(FileChange::working_path)
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|| title.clone());
                let branch_path = change
                    .and_then(|change| change.branch.as_ref())
                    .map(|revision| revision.path.to_string_lossy().into_owned())
                    .unwrap_or_else(|| title.clone());
                let working: SharedString = format!(
                    "{} (Current Working Tree on {})",
                    working_path, plan.current
                )
                .into();
                let branch: SharedString = format!("{} ({})", branch_path, self.branch.name).into();
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!(
                        "COMPARISON_PATCH patch={:?}",
                        document.patch.chars().take(4000).collect::<String>()
                    );
                }
                let saved = self
                    .parked_preview
                    .take()
                    .and_then(|(index, swapped, position)| {
                        (self.preview_change == Some(index) && self.preferences.swapped == swapped)
                            .then_some(position)
                    });
                self.watch_selected();
                self.diff.update(cx, |diff, cx| {
                    if self.refreshing_preview {
                        diff.refresh_document(document, cx);
                    } else {
                        let path = PathBuf::from(&title);
                        diff.set_document(document, title.into(), &path, cx);
                    }
                    diff.set_side_titles(
                        if self.preferences.swapped {
                            [branch, working]
                        } else {
                            [working, branch]
                        },
                        cx,
                    );
                    if let Some(position) = saved {
                        diff.restore_position(position);
                    }
                });
                self.trace_refresh(true, cx);
                self.trace(cx);
            }
            Err(error) => {
                self.loading = false;
                self.preview_loading = false;
                self.preview_stamp = None;
                self.diff.update(cx, |view, cx| view.clear(cx));
                self.error = true;
                self.status = error.to_string();
                self.trace(cx);
            }
            _ => {}
        }
        if self.preview_dirty && !self.preview_loading {
            self.refresh_preview(cx);
        }
        cx.notify();
    }
    fn trace_refresh(&self, changed: bool, cx: &App) {
        if self.refreshing_preview && std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            let (offset, difference) = self.diff.read(cx).position();
            let state = self
                .owner
                .as_ref()
                .and_then(|owner| owner.upgrade())
                .map(|owner| {
                    let client = owner.read(cx);
                    (
                        client.comparison_active,
                        client.comparison_editor_open,
                        client.comparison_tools_open,
                        client.popup.is_some(),
                    )
                });
            rustgit_client::diagnostic!(
                "COMPARISON_REFRESH changed={changed} offset={offset:?} difference={difference} owner={state:?}"
            );
        }
    }
    pub(super) fn set_watch_target(&mut self, target: Option<watch::Target>) {
        if let Some(previous) = &self.watch_target {
            previous.set(None);
        }
        self.watch_target = target;
        self.watch_selected();
    }
    fn watch_selected(&self) {
        if let Some(target) = &self.watch_target {
            target.set(
                (self.preview_requested && self.parked_preview.is_none())
                    .then(|| {
                        self.preview_change
                            .and_then(|index| self.changes[index].working_path())
                            .map(|path| self.repo.root.join(path))
                    })
                    .flatten(),
            );
        }
    }
    pub(super) fn refresh_preview(&mut self, _cx: &mut Context<Self>) {
        if !self.preview_requested || self.parked_preview.is_some() || !self.has_diff_target() {
            self.preview_dirty = false;
            return;
        }
        if self.preview_loading {
            self.preview_dirty = true;
            return;
        }
        let change = Arc::new(self.changes[self.preview_change.unwrap()].clone());
        let epoch = self.epoch + 1;
        if self.worker.submit(
            epoch,
            Some(self.repo.clone()),
            Request::ComparisonDiff(
                self.plan.as_ref().unwrap().clone(),
                change,
                self.preferences.swapped,
                self.preview_stamp,
            ),
        ) {
            self.epoch = epoch;
            self.epochs[Kind::Diff as usize] = epoch;
            self.preview_loading = true;
            self.preview_dirty = false;
            self.refreshing_preview = true;
        }
    }
    fn trace(&self, _: &App) {
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!(
                "COMPARISON_DIFF swapped={} path={:?} error={} status={:?}",
                self.preferences.swapped,
                self.preview_change
                    .map(|index| self.changes[index].path(self.preferences.swapped)),
                self.error || self.preferences_error.is_some(),
                self.preferences_error.as_deref().unwrap_or(&self.status)
            );
        }
    }
    fn rebuild(&mut self) {
        let mut files = Vec::new();
        let mut folders = Vec::new();
        for row in self
            .selection
            .ranges()
            .iter()
            .flat_map(|range| range.clone())
            .filter_map(|index| self.rows.get(index))
        {
            if let Some(change) = row.change() {
                files.push(change);
            } else if let Some((path, _)) = self.rows.folder(row) {
                folders.push(path.clone());
            }
        }
        files.sort_unstable();
        folders.sort_unstable();
        let lead = self.rows.get(self.cursor).map(|row| {
            (
                row.change(),
                self.rows.folder(row).map(|(path, _)| path.clone()),
            )
        });
        self.rows.rebuild(&self.collapsed);
        self.selection = FileSelection::default();
        for (index, row) in self.rows.iter().enumerate() {
            if row
                .change()
                .is_some_and(|change| files.binary_search(&change).is_ok())
                || self
                    .rows
                    .folder(row)
                    .is_some_and(|(path, _)| folders.binary_search(path).is_ok())
            {
                self.selection.choose(index, false, true);
            }
        }
        self.cursor = lead
            .and_then(|(change, path)| {
                self.rows.iter().position(|row| {
                    if let Some(change) = change {
                        row.change() == Some(change)
                    } else {
                        self.rows.folder(row).map(|(path, _)| path) == path.as_ref()
                    }
                })
            })
            .unwrap_or(0);
        self.selection.cursor = (!self.rows.is_empty()).then_some(self.cursor);
        self.update_selection();
    }

    fn update_selection(&mut self) {
        self.selected_files = selected_files(
            &self.changes,
            self.preferences.swapped,
            self.selection
                .ranges()
                .iter()
                .flat_map(|range| range.clone())
                .filter_map(|index| self.rows.get(index))
                .map(|row| {
                    (
                        row.change(),
                        self.rows
                            .folder(row)
                            .map_or(std::path::Path::new(""), |(path, _)| path.as_path()),
                    )
                }),
        );
        if self.preview_change.is_none_or(|index| {
            !self.selected_files.is_empty() && self.selected_files.binary_search(&index).is_err()
        }) {
            self.preview_change = self.rows.tree.file_order.iter().copied().find(|index| {
                self.selected_files.is_empty() || self.selected_files.binary_search(index).is_ok()
            });
        }
        self.trace_selection();
    }
    fn trace_selection(&self) {
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!(
                "COMPARISON_SELECTION cursor={} rows={} ranges={:?} files={} ids={:?} preview={:?}",
                self.cursor,
                self.rows.len(),
                self.selection.ranges(),
                self.selected_files.len(),
                self.selected_files.iter().take(64).collect::<Vec<_>>(),
                self.preview_change
            );
        }
    }
    fn has_diff_target(&self) -> bool {
        self.plan.is_some() && self.preview_change.is_some()
    }
    fn open_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_diff_target() {
            self.show_diff(cx);
            window.focus(&self.diff_focus);
        }
    }
    fn show_diff(&mut self, cx: &mut Context<Self>) {
        if !self.has_diff_target() {
            return;
        }
        self.load_diff(cx);
        let id = cx.entity_id();
        if let Some(owner) = &self.owner {
            let _ = owner.update(cx, |client, cx| {
                if client
                    .comparison
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == id)
                {
                    client.comparison_active = true;
                    client.comparison_editor_open = true;
                    cx.notify();
                }
            });
        }
    }
    fn load_diff(&mut self, cx: &mut Context<Self>) {
        let Some(change) = self
            .preview_change
            .map(|index| Arc::new(self.changes[index].clone()))
        else {
            return;
        };
        if let Some(plan) = &self.plan {
            self.preview_requested = true;
            self.watch_selected();
            self.request(
                Request::ComparisonDiff(plan.clone(), change, self.preferences.swapped, None),
                cx,
            );
        }
    }
    pub(super) fn release_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_requested = false;
        self.parked_preview = None;
        self.preview_dirty = false;
        self.preview_loading = false;
        self.refreshing_preview = false;
        self.preview_stamp = None;
        self.watch_selected();
        self.epoch += 1;
        self.epochs[Kind::Diff as usize] = self.epoch;
        self.worker.cancel_diff(self.epoch);
        self.diff.update(cx, |view, cx| view.clear(cx));
    }

    pub(super) fn suspend_preview(&mut self, cx: &mut Context<Self>) {
        let position = self.diff.update(cx, |view, cx| {
            view.suspend(cx);
            view.park_text(cx)
        });
        if let Some(position) = position
            && let Some(index) = self.preview_change
        {
            self.parked_preview = Some((index, self.preferences.swapped, position));
            self.preview_stamp = None;
            self.watch_selected();
        }
    }

    pub(super) fn resume_preview(&mut self, cx: &mut Context<Self>) {
        if self.parked_preview.is_some() && !self.preview_loading {
            self.load_diff(cx);
        }
    }
    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        self.choose_with(index, false, false, false, cx);
    }
    fn choose_with(
        &mut self,
        index: usize,
        extend: bool,
        toggle: bool,
        lead_only: bool,
        cx: &mut Context<Self>,
    ) {
        if self.rows.is_empty() {
            return;
        }
        self.cursor = index.min(self.rows.len() - 1);
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Center);
        if lead_only {
            self.selection.cursor = Some(self.cursor);
            self.trace_selection();
            cx.notify();
            return;
        }
        let previous = self.preview_change;
        self.selection.choose(self.cursor, extend, toggle);
        self.update_selection();
        if self.preview_requested && (self.preview_change != previous || self.error) {
            self.show_diff(cx);
        }
        cx.notify();
    }
    fn navigate_selection(&mut self, action: &FileNavigation, cx: &mut Context<Self>) {
        let index = match action.target {
            FileTarget::First => 0,
            FileTarget::Last => self.rows.len().saturating_sub(1),
            FileTarget::Step(delta) => self.cursor.saturating_add_signed(delta),
        };
        self.choose_with(index, action.extend, action.toggle, action.lead_only, cx);
    }
    fn select_all(&mut self, cx: &mut Context<Self>) {
        let previous = self.preview_change;
        let cursor = self.cursor;
        self.selection.all(self.rows.len());
        self.cursor = cursor.min(self.rows.len().saturating_sub(1));
        self.selection.cursor = (!self.rows.is_empty()).then_some(self.cursor);
        self.update_selection();
        if self.preview_requested && self.preview_change != previous {
            self.show_diff(cx);
        }
        cx.notify();
    }
    fn navigate_file(&mut self, delta: isize, cx: &mut Context<Self>) {
        let multiple = self.selected_files.len() > 1;
        let mut scope = self
            .rows
            .tree
            .file_order
            .iter()
            .copied()
            .filter(|index| !multiple || self.selected_files.binary_search(index).is_ok());
        let Some(current) = self.preview_change else {
            return;
        };
        let next = if delta > 0 {
            scope
                .find(|index| *index == current)
                .and_then(|_| scope.next())
        } else {
            scope.take_while(|index| *index != current).last()
        };
        let Some(next) = next else {
            return;
        };
        self.preview_change = Some(next);
        if !multiple {
            let path = self.changes[next].path(self.preferences.swapped);
            for parent in path.ancestors().skip(1) {
                self.collapsed.remove(parent);
            }
            self.rebuild();
            let target = self.rows.iter().position(|row| row.change() == Some(next));
            if let Some(row) = target {
                self.selection.choose(row, false, false);
                self.cursor = row;
                self.scroll.scroll_to_item(row, ScrollStrategy::Center);
                self.update_selection();
            }
        }
        self.trace_selection();
        self.show_diff(cx);
    }
    fn folder(&mut self, expand: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(self.cursor) else {
            return;
        };
        if let Some((path, _)) = self.rows.folder(row) {
            let path = path.clone();
            let hidden = path
                .ancestors()
                .any(|parent| self.collapsed.contains(parent));
            if expand && hidden {
                for parent in path.ancestors() {
                    self.collapsed.remove(parent);
                }
                self.rebuild();
            } else if !expand && !hidden {
                self.collapsed.insert(path);
                self.rebuild();
            } else if expand {
                self.choose(self.cursor + 1, cx);
            } else {
                let depth = row.depth;
                let parent = self
                    .rows
                    .iter()
                    .take(self.cursor)
                    .rposition(|row| row.change().is_none() && row.depth < depth);
                if let Some(index) = parent {
                    self.choose(index, cx);
                }
            }
        } else if !expand {
            let depth = row.depth;
            let parent = self
                .rows
                .iter()
                .take(self.cursor)
                .rposition(|row| row.change().is_none() && row.depth < depth);
            if let Some(index) = parent {
                self.choose(index, cx);
            }
        }
        cx.notify();
    }
    fn swap(&mut self, cx: &mut Context<Self>) {
        if self.loading || !self.preferences_loaded {
            return;
        }
        let selected = self.selected_files.clone();
        let lead = self.rows.get(self.cursor).and_then(ComparisonRow::change);
        Arc::make_mut(&mut self.preferences).swapped = !self.preferences.swapped;
        self.reset_tree();
        self.restore_files(&selected, lead);
        if self.preview_requested {
            self.show_diff(cx);
        }
        self.save_preferences(cx);
    }
    fn reset_tree(&mut self) {
        self.rows = VisibleTree {
            tree: ComparisonTree::new(&self.changes, self.preferences.swapped),
            indices: Vec::new(),
        };
        self.selection = FileSelection::default();
    }

    fn restore_files(&mut self, selected: &[usize], lead: Option<usize>) {
        for index in selected {
            for parent in self.changes[*index]
                .path(self.preferences.swapped)
                .ancestors()
                .skip(1)
            {
                self.collapsed.remove(parent);
            }
        }
        self.rebuild();
        self.selection = FileSelection::default();
        for (index, row) in self.rows.iter().enumerate() {
            if row
                .change()
                .is_some_and(|change| selected.binary_search(&change).is_ok())
            {
                self.selection.choose(index, false, true);
            }
        }
        self.cursor = lead
            .and_then(|change| {
                self.rows
                    .iter()
                    .position(|row| row.change() == Some(change))
            })
            .or(self.selection.cursor)
            .unwrap_or(0);
        self.selection.cursor = (!self.rows.is_empty()).then_some(self.cursor);
        self.update_selection();
    }
    fn retry_preferences(&mut self, cx: &mut Context<Self>) {
        self.preferences = Arc::new(*self.preferences);
        self.save_preferences(cx);
    }
    fn save_preferences(&mut self, cx: &mut Context<Self>) {
        self.save_task.take();
        let writer = self.pending.clone();
        let revision = writer.advance();
        let value = self.preferences.clone();
        let root = self.repo.root.clone();
        self.save_task = Some(cx.spawn(async move |this, cx| {
            let pending = writer.clone();
            let result = cx
                .background_spawn(async move { writer.save_if_current(&root, value, revision) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !Arc::ptr_eq(&pending, &this.pending) || !pending.is_current(revision) {
                    return;
                }
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!("COMPARISON_SAVE error={}", result.is_err());
                }
                if let Err(error) = result {
                    let selected = this.selected_files.clone();
                    let lead = this.rows.get(this.cursor).and_then(ComparisonRow::change);
                    if let Ok(Some(saved)) = pending.rollback(revision) {
                        this.preferences = saved;
                        this.reset_tree();
                        this.restore_files(&selected, lead);
                        if this.preview_requested {
                            this.show_diff(cx);
                        }
                    }
                    this.preferences_error =
                        Some(format!("Cannot save the comparison preferences: {error}"));
                    this.trace(cx);
                    cx.notify();
                } else {
                    this.preferences_error = None;
                    this.trace(cx);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }
    fn flush(&mut self, cx: &mut Context<Self>) -> bool {
        self.save_task.take();
        if !self.preferences_loaded {
            return true;
        }
        if let Err(error) = self
            .pending
            .flush(&self.repo.root, self.preferences.clone())
        {
            self.preferences_error =
                Some(format!("Cannot save the comparison preferences: {error}"));
            self.trace(cx);
            cx.notify();
            return false;
        }
        self.preferences_error = None;
        true
    }
}

impl WorkingComparison {
    fn trace_action(&self, action: &str, window: &Window) {
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!(
                "COMPARISON_ACTION name={action} tree={} diff={}",
                self.focus.is_focused(window),
                self.diff_focus.is_focused(window)
            );
        }
    }
    fn defer_focus(&self, editor: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.clone() else {
            return;
        };
        let id = cx.entity_id();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |client, cx| {
                if client.popup.is_none()
                    && let Some(comparison) = client
                        .comparison
                        .as_ref()
                        .filter(|view| view.entity_id() == id)
                {
                    let focus = if editor {
                        if client.comparison_active && client.comparison_editor_open {
                            comparison.read(cx).editor_focus()
                        } else {
                            client.focus.clone()
                        }
                    } else {
                        client.revisions.hide();
                        client.comparison_tools_open = true;
                        comparison.read(cx).file_focus()
                    };
                    window.focus(&focus);
                    cx.notify();
                }
            });
        });
    }
    fn defer_close(&self, full: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.clone() else {
            return;
        };
        let id = cx.entity_id();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |client, cx| {
                if client
                    .comparison
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == id)
                {
                    if full {
                        client.close_working_comparison(window, cx);
                    } else {
                        client.close_working_comparison_editor(window, cx);
                    }
                }
            });
        });
    }
    pub(super) fn editor(&self) -> Entity<ComparisonEditor> {
        self.editor.clone()
    }
}

pub(super) struct ComparisonEditor {
    owner: WeakEntity<WorkingComparison>,
    focus: FocusHandle,
    diff: Entity<crate::diff_view::DiffView>,
}

impl Render for ComparisonEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .key_context("BranchComparison")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Close, window, cx| {
                let _ = this
                    .owner
                    .update(cx, |view, cx| view.defer_close(false, window, cx));
            }))
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                let _ = this.owner.update(cx, |view, cx| {
                    view.trace_action("escape-editor", window);
                    view.defer_focus(false, window, cx);
                });
            }))
            .on_action(cx.listener(|this, _: &NextDiff, _, cx| {
                this.diff.update(cx, |diff, cx| diff.navigate(1, cx))
            }))
            .on_action(cx.listener(|this, _: &PreviousDiff, _, cx| {
                this.diff.update(cx, |diff, cx| diff.navigate(-1, cx))
            }))
            .on_action(cx.listener(|this, _: &NextFile, _, cx| {
                let _ = this.owner.update(cx, |view, cx| view.navigate_file(1, cx));
            }))
            .on_action(cx.listener(|this, _: &PreviousFile, _, cx| {
                let _ = this.owner.update(cx, |view, cx| view.navigate_file(-1, cx));
            }))
            .on_action(cx.listener(|this, _: &ShowDiff, window, cx| {
                let _ = this.owner.update(cx, |view, cx| {
                    view.trace_action("diff-editor", window);
                    view.show_diff(cx);
                });
            }))
            .child(self.diff.clone())
            .into_any_element()
    }
}

impl Render for WorkingComparison {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self
            .plan
            .as_ref()
            .map(|plan| {
                if self.preferences.swapped {
                    format!(
                        "Difference between files in {} and current working tree on {}",
                        self.branch.name, plan.current
                    )
                } else {
                    format!(
                        "Difference between current working tree on {} and files in {}",
                        plan.current, self.branch.name
                    )
                }
            })
            .unwrap_or_else(|| {
                if self.error {
                    "Could not load comparison".into()
                } else {
                    "Loading…".into()
                }
            });
        let diff_available = self.has_diff_target() && !self.loading;
        let copy_available = !self.loading && !self.selected_files.is_empty();
        div().size_full().min_h_0().relative().flex().flex_col().key_context("ComparisonFiles").track_focus(&self.focus)
            .on_action(cx.listener(|this,_:&Next,_,cx|this.choose(this.cursor+1,cx)))
            .on_action(cx.listener(|this,_:&Previous,_,cx|this.choose(this.cursor.saturating_sub(1),cx)))
            .on_action(cx.listener(|this,_:&First,window,cx|{this.trace_action("first",window);this.choose(0,cx)}))
            .on_action(cx.listener(|this,_:&Last,_,cx|this.choose(this.rows.len().saturating_sub(1),cx)))
            .on_action(cx.listener(|this,action:&FileNavigation,_,cx|this.navigate_selection(action,cx)))
            .on_action(cx.listener(|this,_:&SelectAll,_,cx|this.select_all(cx)))
            .on_action(cx.listener(|this,_:&ToggleSelection,_,cx|this.choose_with(this.cursor,false,true,false,cx)))
            .on_action(cx.listener(|this,_:&NextFile,_,cx|this.navigate_file(1,cx)))
            .on_action(cx.listener(|this,_:&PreviousFile,_,cx|this.navigate_file(-1,cx)))
            .on_action(cx.listener(|this,_:&Expand,window,cx|{this.trace_action("expand",window);this.folder(true,cx)}))
            .on_action(cx.listener(|this,_:&Collapse,_,cx|this.folder(false,cx)))
            .on_action(cx.listener(|this,_:&ShowDiff,window,cx|{this.trace_action("diff-tree",window);this.open_diff(window,cx);}))
            .on_action(cx.listener(|this,_:&GetFromBranch,window,cx|this.get_from_branch(window,cx)))
            .on_action(cx.listener(|this,_:&ContextMenu,window,cx|{let offset=this.scroll.0.borrow().base_handle.offset().y;this.open_context(point(px(20.),px(176.+this.cursor as f32*24.)+offset),window,cx)}))
            .on_action(cx.listener(|this,_:&NextDiff,_,cx|this.diff.update(cx,|diff,cx|diff.navigate(1,cx))))
            .on_action(cx.listener(|this,_:&PreviousDiff,_,cx|this.diff.update(cx,|diff,cx|diff.navigate(-1,cx))))
            .on_action(cx.listener(|this,_:&Close,window,cx|this.defer_close(true,window,cx)))
            .on_action(cx.listener(|this,_:&Escape,window,cx|{this.trace_action("escape-tree",window);this.defer_focus(true,window,cx)}))
            .child(div().h(px(40.)).flex_shrink_0().px(px(12.)).flex().items_center().gap(px(6.))
                .child(div().flex_1().min_w_0().text_ellipsis().child(self.title()))
                .child(tool("close","Close Changes (Ctrl+F4)").on_click(cx.listener(|this,_,window,cx|this.defer_close(true,window,cx)))))
            .child(div().h(px(64.)).flex_shrink_0().px(px(12.)).pt(px(8.)).whitespace_normal().child(label))
            .child(div().h(px(28.)).flex_shrink_0().px(px(12.)).child(div().id("swap-comparison").occlude().text_color(rgb(BLUE)).cursor_pointer().opacity(if self.loading{0.4}else{1.}).child("Swap Branches").on_click(cx.listener(|this,_,window,cx|{window.focus(&this.focus);this.swap(cx)}))))
            .child(div().flex_1().min_h_0().flex().flex_col()
                .child(div().h(px(32.)).flex_shrink_0().px(px(8.)).flex().items_center().gap(px(8.))
                    .child(tool_enabled("diff", if diff_available { "Show Diff (Ctrl+D)" } else { "Select a file in the comparison" }, diff_available)
                        .on_click(cx.listener(|this,_,window,cx|this.open_diff(window,cx))))
                    .child(tool_enabled("get-from-branch", if copy_available { "Get from Branch" } else { "Select files to get from the branch" }, copy_available)
                        .on_click(cx.listener(|this,_,window,cx|this.get_from_branch(window,cx))))
                    .child(format!("{} files",self.changes.len())))
                .child(div().flex_1().min_h_0().relative()
                    .child(uniform_list("working-comparison-files",self.rows.len(),cx.processor(|this,range:std::ops::Range<usize>,_,cx|range.map(|index|{
                        let row = &this.rows[index];
                        let slot = this.rows.indices[index];
                        let change = row.change();
                        let (glyph, label) = if let Some(change) = change {
                            let path = this.changes[change].path(this.preferences.swapped);
                            (file_icon(path), path.file_name().unwrap_or_default().to_string_lossy().into_owned())
                        } else {
                            (icon("folder"), this.rows.folder(row).expect("folder row").1.clone())
                        };
                        div().id(index).w_full().h(px(24.)).pl(px(8.+row.depth as f32*14.)).flex().items_center().gap(px(5.)).bg(rgb(if this.selection.contains(index){SELECTED}else{PANEL})).when(index==this.cursor && !this.selection.contains(index),|view|view.border_1().border_color(rgb(SELECTED)))
                            .child(glyph)
                            .child(div().min_w_0().text_ellipsis().text_color(rgb(match change.map(|i|this.changes[i].kind(this.preferences.swapped)){Some(b'A')=>0x6aab73,Some(b'D')=>MUTED,Some(_)=>BLUE,None=>TEXT})).child(label))
                            .on_mouse_down(MouseButton::Right,cx.listener(move |this,event:&MouseDownEvent,window,cx|{
                                cx.stop_propagation();
                                let Ok(index) = this.rows.indices.binary_search(&slot) else { return; };
                                if !this.selection.contains(index) { this.choose(index,cx); }
                                this.open_context(event.position-point(px(42.),px(44.)),window,cx);
                            }))
                            .on_click(cx.listener(move |this,event:&ClickEvent,window,cx|{
                                let Ok(index) = this.rows.indices.binary_search(&slot) else { return; };
                                window.focus(&this.focus);
                                let modifiers=event.modifiers();
                                this.choose_with(index,modifiers.shift,modifiers.control,false,cx);
                                if event.click_count()==2
                                    && let Some((path, _)) = this.rows.folder(&this.rows[index])
                                {
                                    let expand = path.ancestors().any(|path| this.collapsed.contains(path));
                                    this.folder(expand,cx);
                                }
                            })).into_any_element()
                    }).collect())).size_full().track_scroll(self.scroll.clone()))
                    .child(crate::scrollbar::list_bar(&self.scroll))
                    .when(self.rows.is_empty() && !self.loading && !self.error,|view|view.child(div().absolute().inset_0().flex().justify_center().items_center().text_color(rgb(MUTED)).child("No differences")))))
            .child(div().flex_shrink_0().px(px(12.)).py(px(6.)).whitespace_normal().text_color(rgb(if self.error || self.preferences_error.is_some(){0xe98b88}else{MUTED}))
                .child(self.preferences_error.clone().unwrap_or_else(||self.status.clone()))
                .when(self.error || self.preferences_error.is_some(),|view|view.child(button("Retry").on_click(cx.listener(|this,_,_,cx|{if this.preferences_error.is_some(){this.retry_preferences(cx);}else if this.plan.is_none(){this.request(Request::CompareWorkingTree(this.branch.clone()),cx);}else{this.show_diff(cx);}})))))
            .when_some(self.menu_position, |view, position| view.child(self.context_menu(position,cx)))
    }
}
