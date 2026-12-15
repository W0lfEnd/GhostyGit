use super::*;
use editor_groups_ui::{StripItem, TabRow};

fn tab_target(group: u64, id: u64) -> TabTarget {
    if group == 0 {
        TabTarget::Editor(id)
    } else {
        TabTarget::Group(group, id)
    }
}

fn tab_move(
    ids: impl Iterator<Item = u64>,
    count: usize,
    id: u64,
    before: Option<u64>,
) -> Option<(usize, usize)> {
    let mut source = None;
    let mut target = before.is_none().then_some(count);
    for (index, current) in ids.enumerate() {
        if id == current {
            source = Some(index);
        }
        if before == Some(current) {
            target = Some(index);
        }
    }
    let source = source?;
    let target = target?;
    let slot = target - usize::from(source < target);
    (slot != source).then_some((source, slot))
}

fn tab_after_close(
    mode: AfterClose,
    recent: &[u64],
    mut ids: impl Iterator<Item = u64> + Clone,
    closing: u64,
) -> Option<u64> {
    if mode == AfterClose::Recent
        && let Some(&id) = recent
            .iter()
            .rev()
            .find(|&&id| id != closing && ids.clone().any(|tab| tab == id))
    {
        return Some(id);
    }
    let mut left = None;
    for id in ids.by_ref() {
        if id == closing {
            let right = ids.next();
            return if mode == AfterClose::Right {
                right.or(left)
            } else {
                left.or(right)
            };
        }
        left = Some(id);
    }
    None
}
use rustgit_client::editor_file::{Loaded, Version};
use rustgit_client::editor_tab_settings::{
    AfterClose, CloseButton, Placement, Preferences as TabPreferences,
};
use std::{cell::Cell, path::Path, rc::Rc};

struct SearchJump {
    path: PathBuf,
    fingerprint: [u8; 32],
    range: std::ops::Range<usize>,
}
#[path = "tab_menu_ui.rs"]
mod tab_menu_ui;
pub(super) use tab_menu_ui::Target as TabTarget;
#[path = "editor_groups_ui.rs"]
mod editor_groups_ui;
#[path = "editor_session_ui.rs"]
mod editor_session_ui;
#[path = "editor_tab_settings_ui.rs"]
mod editor_tab_settings_ui;
#[path = "editor_tab_strip.rs"]
mod editor_tab_strip;
pub(super) use editor_tab_strip::tab_title;

actions!(files, [SaveFile, CloseFile, NextTab, PreviousTab]);

pub(super) fn bind_keys(cx: &mut App) {
    tab_menu_ui::bind_keys(cx);
    editor_tab_settings_ui::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-s", SaveFile, None),
        KeyBinding::new(
            "ctrl-f4",
            CloseFile,
            Some("GitClient && !BranchComparison && !ComparisonFiles"),
        ),
        KeyBinding::new("ctrl-tab", NextTab, Some("GitClient")),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, Some("GitClient")),
    ]);
}

struct Tab {
    id: u64,
    version: Arc<Version>,
    editor: Entity<Editor>,
    revision: u64,
    dirty: bool,
    preview_only: bool,
    markdown: markdown_ui::Mode,
    _observation: Subscription,
    _limit: Subscription,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

struct RevisionTab {
    source: rustgit_client::revision_browser::Entry,
    id: u64,
    revision: String,
    path: PathBuf,
    editor: Entity<Editor>,
}

#[derive(Clone)]
pub(super) enum After {
    CloseWindow,
    Open(PathBuf),
}

pub(super) const COMMIT_PREVIEW_TAB: u64 = u64::MAX;
const WORKING_PREVIEW_TAB: u64 = COMMIT_PREVIEW_TAB - 1;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct WorkingFile {
    pub(super) path: PathBuf,
    pub(super) untracked: bool,
}

struct FilePreviewTab {
    id: u64,
    path: PathBuf,
    revision: Option<(String, String)>,
}

pub(super) struct CommitPreview {
    id: String,
    path: PathBuf,
    title: SharedString,
    local: Option<rustgit_client::revision_browser::Entry>,
    pub(super) active: bool,
    pub(super) failed: bool,
    pub(super) view: Option<Entity<crate::diff_view::DiffView>>,
    parked: Option<(Point<Pixels>, usize)>,
}

pub(super) struct State {
    session: editor_session_ui::Session,
    groups: editor_groups_ui::Groups,
    group_focus_pending: Option<u64>,
    menu: Option<tab_menu_ui::Menu>,
    menu_focus: FocusHandle,
    pinned: HashSet<u64>,
    reopen: VecDeque<tab_menu_ui::Closed>,
    recent_tabs: Vec<u64>,
    tab_scroll: ScrollHandle,
    tab_preferences: TabPreferences,
    tab_settings_window: Option<WindowHandle<editor_tab_settings_ui::Dialog>>,
    tabs: Vec<Tab>,
    revision_tabs: Vec<RevisionTab>,
    file_previews: Vec<FilePreviewTab>,
    working_preview: Option<WorkingFile>,
    pub(super) active_file_preview: Option<u64>,
    pub(super) working_view: Option<Entity<crate::working_editor_ui::WorkingEditor>>,
    working_editor: Option<u64>,
    working_save: Option<Task<()>>,
    working_save_ids: Vec<u64>,
    next_preview_id: u64,
    pub(super) images: super::image_preview_ui::State,
    pub(super) markdown: markdown_ui::State,
    order: Vec<u64>,
    next_id: u64,
    pending: Option<After>,
    closed: VecDeque<u64>,
    closed_views: VecDeque<(
        PathBuf,
        rustgit_client::editor_session::View,
        markdown_ui::Mode,
    )>,
    search_jump: Option<SearchJump>,
    pending_file: Option<Loaded>,
    open_retry: Option<Task<()>>,
    saving: Option<u64>,
    saving_revision: u64,
    save_queue: VecDeque<u64>,
    save_error: Option<String>,
    save_retry: Option<Task<()>>,
    pub(super) editor_focus_pending: bool,
    log_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    budget: rustgit_client::editor_file::Budget,
    history_budget: rustgit_client::editor_file::Budget,
    watcher: Option<watch::Files>,
    refresh_queue: VecDeque<u64>,
    refreshing: Option<(u64, Arc<Version>)>,
    conflict: Option<super::file_conflict_ui::Data>,
    conflict_opening: bool,
    conflict_window: Option<WindowHandle<super::file_conflict_ui::FileConflict>>,
}

impl State {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            session: Default::default(),
            groups: Default::default(),
            group_focus_pending: None,
            menu: None,
            menu_focus: cx.focus_handle(),
            pinned: HashSet::new(),
            reopen: VecDeque::new(),
            recent_tabs: Vec::new(),
            tab_scroll: ScrollHandle::new(),
            tab_preferences: TabPreferences::read().unwrap_or_default(),
            tab_settings_window: None,
            tabs: Vec::new(),
            revision_tabs: Vec::new(),
            file_previews: Vec::new(),
            working_preview: None,
            active_file_preview: None,
            working_view: None,
            working_editor: None,
            working_save: None,
            working_save_ids: Vec::new(),
            next_preview_id: rustgit_client::editor_session::FIRST_IMAGE_TAB,
            images: super::image_preview_ui::State::default(),
            markdown: markdown_ui::State::new(),
            order: vec![0],
            next_id: 1,
            pending: None,
            closed: VecDeque::new(),
            closed_views: VecDeque::new(),
            search_jump: None,
            pending_file: None,
            open_retry: None,
            saving: None,
            saving_revision: 0,
            save_queue: VecDeque::new(),
            save_error: None,
            save_retry: None,
            editor_focus_pending: false,
            log_bounds: Rc::new(Cell::new(None)),
            budget: rustgit_client::editor_file::Budget::new(16 * 1024 * 1024),
            history_budget: rustgit_client::editor_file::Budget::new(24 * 1024 * 1024),
            watcher: None,
            refresh_queue: VecDeque::new(),
            refreshing: None,
            conflict: None,
            conflict_opening: false,
            conflict_window: None,
        }
    }
}

#[derive(Clone)]
struct DraggedTab {
    id: u64,
    group: u64,
    title: SharedString,
}
impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(28.))
            .px(px(9.))
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(5.))
            .child(self.title.clone())
    }
}

impl Client {
    pub(super) fn reserve_comparison_text(
        &self,
        bytes: usize,
    ) -> Option<rustgit_client::editor_file::Lease> {
        self.editors.budget.reserve(bytes)
    }
    pub(super) fn commit_preview_active(&self) -> bool {
        !self.comparison_active
            && self.nav.preview.is_none()
            && self
                .commit_preview
                .as_ref()
                .is_some_and(|preview| preview.active)
    }

    pub(super) fn open_commit_preview(
        &mut self,
        id: String,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.open_revision_diff(id, path, None, cx);
    }

    pub(super) fn open_revision_diff(
        &mut self,
        id: String,
        path: PathBuf,
        local: Option<rustgit_client::revision_browser::Entry>,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let same = self.commit_preview.as_ref().is_some_and(|preview| {
            preview.id == id
                && preview.path == path
                && preview.local.is_none()
                && local.is_none()
                && !preview.failed
        });
        if !same {
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            self.commit_preview = Some(CommitPreview {
                title: if local.is_some() {
                    format!("Compare with Local: {name}")
                } else {
                    format!("Repository Diff: {name}")
                }
                .into(),
                id,
                path,
                local,
                active: false,
                failed: false,
                view: None,
                parked: None,
            });
            if !self.editors.order.contains(&COMMIT_PREVIEW_TAB) {
                self.editors.order.push(COMMIT_PREVIEW_TAB);
            }
            self.retry_commit_preview(cx);
        }
        self.activate_editor_tab(COMMIT_PREVIEW_TAB, cx);
    }

    fn retry_commit_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = &self.commit_preview {
            let request = if let Some(entry) = &preview.local {
                Request::RevisionDiff(preview.path.clone(), entry.clone())
            } else {
                Request::CommitDiff(preview.id.clone(), preview.path.clone())
            };
            self.request(request, cx);
        }
    }

    pub(super) fn receive_commit_preview(
        &mut self,
        document: rustgit_client::diff::Document,
        cx: &mut Context<Self>,
    ) {
        if let Some(preview) = &mut self.commit_preview {
            let title = preview.title.clone();
            let position = preview.parked.take();
            let view = cx.new(crate::diff_view::DiffView::new);
            view.update(cx, |view, cx| {
                view.set_document(document, title, &preview.path, cx);
                if let Some(position) = position {
                    view.restore_position(position);
                }
                if preview.local.is_some() {
                    view.set_side_titles([preview.id[..8].to_owned().into(), "Local".into()], cx);
                }
            });
            preview.view = Some(view);
            preview.failed = false;
        }
    }

    pub(super) fn close_commit_preview(&mut self, cx: &mut Context<Self>) {
        if self.commit_preview.is_none() {
            return;
        }
        self.remember_closed_tab(COMMIT_PREVIEW_TAB);
        self.epoch += 1;
        self.epochs[Kind::CommitPreview as usize] = self.epoch;
        self.worker.cancel_commit_preview(self.epoch);
        self.hide_editor_tab(COMMIT_PREVIEW_TAB, cx);
        self.commit_preview = None;
    }

    pub(super) fn commit_preview_content(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(preview) = &self.commit_preview else {
            return div().into_any_element();
        };
        if let Some(view) = &preview.view {
            return div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(view.clone())
                .into_any_element();
        }
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_color(rgb(MUTED))
            .child(if preview.failed {
                "Could not load the diff"
            } else {
                "Loading diff…"
            })
            .when(preview.failed, |view| {
                view.child(button("Retry").on_click(cx.listener(|this, _, _, cx| {
                    this.retry_commit_preview(cx);
                })))
            })
            .into_any_element()
    }

    fn editor_active(&self, id: u64) -> bool {
        if id == COMMIT_PREVIEW_TAB {
            return self.commit_preview_active();
        }
        if self.comparison_active {
            return false;
        }
        if self.editors.session.waiting_primary == Some(id) {
            return true;
        }
        if self.editors.active_file_preview == Some(id) {
            return true;
        }
        self.nav.preview.as_ref().is_some_and(|active| {
            self.editors
                .tabs
                .iter()
                .any(|tab| tab.id == id && active.entity_id() == tab.editor.entity_id())
                || self
                    .editors
                    .revision_tabs
                    .iter()
                    .any(|tab| tab.id == id && active.entity_id() == tab.editor.entity_id())
        })
    }

    pub(super) fn activate_revision_file(
        &mut self,
        revision: &str,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self
            .editors
            .revision_tabs
            .iter()
            .find(|tab| tab.revision == revision && tab.path == path)
        else {
            return self.activate_session_revision(revision, path, cx);
        };
        let id = tab.id;
        if !self.focus_open_group_tab(id, cx) {
            self.activate_editor_tab(id, cx);
        }
        true
    }

    pub(super) fn open_revision_file(
        &mut self,
        revision: String,
        path: PathBuf,
        text: String,
        source: rustgit_client::revision_browser::Entry,
        cx: &mut Context<Self>,
    ) {
        if self.activate_revision_file(&revision, &path, cx) {
            return;
        }
        let Some(lease) = self
            .editors
            .budget
            .reserve(text.len())
            .filter(|_| self.editors.revision_tabs.len() + self.editors.tabs.len() < 32)
        else {
            self.report_push_error(
                "Close file tabs to free space for this revision.".into(),
                cx,
            );
            return;
        };
        let editor = cx.new(|cx| {
            Editor::file(text, true, cx)
                .with_file_syntax(&path)
                .with_line_numbers()
                .with_budget(lease)
                .with_history_budget(&self.editors.history_budget)
        });
        let id = self.editors.next_id;
        self.editors.next_id += 1;
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("REVISION file id={id} commit={revision} path={path:?}");
        }
        self.editors.revision_tabs.push(RevisionTab {
            source,
            id,
            revision,
            path,
            editor,
        });
        self.editors.order.push(id);
        self.activate_new_primary_tab(id, cx);
    }

    pub(super) fn activate_existing_file(
        &mut self,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = self
            .editors
            .tabs
            .iter()
            .find(|tab| tab.version.path == path)
            .map(|tab| tab.id)
        else {
            return self.activate_session_working(path, cx);
        };
        if let Some(tab) = self.editors.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.preview_only = false;
        }
        self.restore_closed_view(id, cx);
        if self.focus_open_group_tab(id, cx) {
            return true;
        }
        let newly_opened = !self.editors.order.contains(&id);
        if newly_opened {
            self.editors.order.push(id);
        }
        if self.editors.closed.contains(&id) {
            self.editors.closed.retain(|&item| item != id);
            if let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id) {
                tab.editor.update(cx, |editor, cx| {
                    editor.resume_file_view(&tab.version.path, cx)
                });
            }
            if self.watch_diagnostics {
                rustgit_client::diagnostic!("EDITOR reopened id={id}");
            }
        }
        self.activate_editor_tab(id, cx);
        if newly_opened {
            self.trim_editor_tabs(0, id, cx);
        }
        true
    }

    pub(super) fn dirty_file(&self, path: &Path) -> bool {
        self.editors
            .tabs
            .iter()
            .any(|tab| tab.version.path == path && tab.dirty)
    }

    pub(super) fn saving_working_edit(&self) -> bool {
        self.editors.working_save.is_some()
            || self.editors.saving.is_some()
            || !self.editors.save_queue.is_empty()
            || self.editors.working_editor.is_some_and(|id| {
                self.editors
                    .tabs
                    .iter()
                    .any(|tab| tab.id == id && tab.dirty)
            })
    }

    pub(super) fn receive_editor_file(&mut self, file: Loaded, cx: &mut Context<Self>) {
        self.receive_editor_file_inner(file, true, cx);
    }

    fn receive_editor_file_inner(
        &mut self,
        file: Loaded,
        save_closed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "PROJECT file={:?} bytes={}",
                file.version.path,
                file.text.len()
            );
        }
        if self.activate_existing_file(&file.version.path, cx) {
            return;
        }
        // Keep open files and their undo history bounded. Never evict a dirty tab.
        let mut lease = self.editors.budget.reserve(file.text.len());
        let mut evicted = false;
        while self.editors.tabs.len() >= 32 || lease.is_none() {
            let candidate = self.editors.closed.iter().copied().find(|id| {
                self.editors.saving != Some(*id)
                    && self.editors.working_editor != Some(*id)
                    && self
                        .editors
                        .tabs
                        .iter()
                        .any(|tab| tab.id == *id && !tab.dirty)
            });
            let Some(id) = candidate else { break };
            self.evict_closed_editor(id, cx);
            evicted = true;
            if lease.is_none() {
                lease = self.editors.budget.reserve(file.text.len());
            }
        }
        if self.editors.tabs.len() >= 32 || lease.is_none() {
            if evicted {
                self.editors.pending_file = Some(file);
                if self.editors.open_retry.is_none() {
                    self.editors.open_retry = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(16))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.editors.open_retry.take();
                            this.retry_pending_editor_file(cx);
                        });
                    }));
                }
                return;
            }
            if save_closed && !self.editors.closed.is_empty() {
                self.editors.pending_file = Some(file);
                self.save_all_editors(false, cx);
                return;
            }
            if !save_closed
                && (self.editors.saving.is_some() || !self.editors.save_queue.is_empty())
            {
                self.editors.pending_file = Some(file);
                return;
            }
            self.report_push_error("Close some file tabs before opening another file. The editor limit is 32 files or 16 MiB of text.".into(), cx);
            return;
        }
        let id = self.create_file_editor(file, lease.expect("reserved editor text"), false, cx);
        self.editors.order.push(id);
        self.activate_new_primary_tab(id, cx);
        self.status.clear();
    }

    fn create_file_editor(
        &mut self,
        file: Loaded,
        lease: rustgit_client::editor_file::Lease,
        preview_only: bool,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.editors.next_id;
        self.editors.next_id += 1;
        self.insert_file_editor(id, file, lease, preview_only, cx);
        id
    }

    fn insert_file_editor(
        &mut self,
        id: u64,
        file: Loaded,
        lease: rustgit_client::editor_file::Lease,
        preview_only: bool,
        cx: &mut Context<Self>,
    ) {
        let version = Arc::new(file.version);
        let editor = cx.new(|cx| {
            Editor::file(file.text, false, cx)
                .with_file_syntax(&version.path)
                .with_line_numbers()
                .with_budget(lease)
                .with_history_budget(&self.editors.history_budget)
        });
        let limit = cx.subscribe(&editor, |this, _, _: &crate::input::LimitReached, cx| {
            this.report_push_error("The editor text limit is 2 MiB per file and 16 MiB in total. Close a file tab or reduce the text.".into(), cx);
        });
        let revision = editor.read(cx).revision();
        let observation = cx.observe(&editor, move |this, editor, cx| {
            let Some(tab) = this.editors.tabs.iter_mut().find(|tab| tab.id == id) else {
                return;
            };
            let editor = editor.read(cx);
            if editor.revision() != tab.revision {
                tab.revision = editor.revision();
                tab.dirty = !tab.version.matches_text(&editor.text());
                if this.watch_diagnostics {
                    rustgit_client::diagnostic!(
                        "EDITOR changed id={} dirty={} bytes={}",
                        id,
                        tab.dirty,
                        editor.text().len()
                    );
                }
                if tab.dirty && this.editors.working_editor == Some(id) {
                    this.schedule_working_save(id, cx);
                }
                cx.notify();
            }
        });
        self.editors.tabs.push(Tab {
            id,
            version,
            editor,
            revision,
            dirty: false,
            preview_only,
            markdown: markdown_ui::Mode::Source,
            _observation: observation,
            _limit: limit,
            bounds: Rc::new(Cell::new(None)),
        });
        if !preview_only {
            self.restore_closed_view(id, cx);
        }
        self.sync_editor_watch();
        self.editors.refresh_queue.push_back(id);
    }

    pub(super) fn show_editable_working_preview(
        &mut self,
        preview: &mut rustgit_client::working_diff::Preview,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(file) = preview.after.take() else {
            self.release_working_editor(cx);
            return false;
        };
        let path = file.version.path.clone();
        let before = preview.before();
        if self.editors.working_view.as_ref().is_some_and(|view| {
            view.read(cx)
                .matches(&path, before.map(|text| text.as_str()))
        }) {
            return true;
        }
        self.release_working_editor(cx);
        let id = if let Some(tab) = self
            .editors
            .tabs
            .iter()
            .find(|tab| tab.version.path == path)
        {
            tab.id
        } else {
            let lease = self.editors.budget.reserve(file.text.len());
            let Some(lease) = lease.filter(|_| self.editors.tabs.len() < 32) else {
                return false;
            };
            if let Some(id) = self.session_working_id(&path) {
                self.insert_file_editor(id, file, lease, false, cx);
                self.finish_session_file(id, cx);
                id
            } else {
                let id = self.create_file_editor(file, lease, true, cx);
                self.editors.closed.push_back(id);
                id
            }
        };
        let source = self
            .editors
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .unwrap()
            .editor
            .clone();
        self.editors.working_editor = Some(id);
        let before = before.cloned();
        self.editors.working_view = Some(
            cx.new(|cx| crate::working_editor_ui::WorkingEditor::new(path, before, source, cx)),
        );
        cx.notify();
        true
    }

    pub(super) fn release_working_editor(&mut self, cx: &mut Context<Self>) {
        self.editors.working_view = None;
        if let Some(id) = self.editors.working_editor.take() {
            if self.unused_preview_editor(id) {
                self.remove_editor_tab(id, cx);
            } else if self.editors.closed.contains(&id)
                && let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id)
            {
                tab.editor
                    .update(cx, |editor, _| editor.suspend_rendering());
            }
        }
    }

    fn unused_preview_editor(&self, id: u64) -> bool {
        self.editors.working_editor != Some(id)
            && self.editors.saving != Some(id)
            && self
                .editors
                .tabs
                .iter()
                .any(|tab| tab.id == id && tab.preview_only && !tab.dirty)
    }

    fn schedule_working_save(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.editors.working_save_ids.contains(&id) {
            self.editors.working_save_ids.push(id);
        }
        self.editors.working_save = Some(cx.spawn(async move |owner, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
            let _ = owner.update(cx, |this, cx| {
                this.editors.working_save.take();
                for id in std::mem::take(&mut this.editors.working_save_ids) {
                    if !this.editors.save_queue.contains(&id) {
                        this.editors.save_queue.push_back(id);
                    }
                }
                this.flush_editor_saves(cx);
            });
        }));
    }

    fn retry_pending_editor_file(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = self.editors.pending_file.take() {
            self.receive_editor_file_inner(file, false, cx);
        }
    }

    pub(super) fn open_working_preview(&mut self, file: WorkingFile, cx: &mut Context<Self>) {
        if self.busy || self.editors.pending.is_some() {
            return;
        }
        if self.editors.working_preview.is_none() {
            self.editors.order.push(WORKING_PREVIEW_TAB);
        }
        self.editors.working_preview = Some(file);
        self.activate_editor_tab(WORKING_PREVIEW_TAB, cx);
    }

    pub(super) fn open_project_image(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_image_tab(path, None, cx);
    }

    pub(super) fn open_revision_image(
        &mut self,
        path: PathBuf,
        revision: String,
        oid: String,
        cx: &mut Context<Self>,
    ) {
        self.open_image_tab(path, Some((revision, oid)), cx);
    }

    fn open_image_tab(
        &mut self,
        path: PathBuf,
        revision: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.editors.pending.is_some() {
            return;
        }
        let id = if let Some(tab) = self
            .editors
            .file_previews
            .iter()
            .find(|tab| tab.path == path && tab.revision == revision)
        {
            tab.id
        } else {
            if self.editors.file_previews.len() >= 32 {
                self.report_push_error(
                    "Close some file tabs before opening another file.".into(),
                    cx,
                );
                return;
            }
            let mut id = self.editors.next_preview_id;
            if id <= u64::MAX / 2 {
                id = rustgit_client::editor_session::FIRST_IMAGE_TAB;
            }
            while self.editors.file_previews.iter().any(|tab| tab.id == id) {
                id -= 1;
            }
            self.editors.next_preview_id = id - 1;
            self.editors.order.push(id);
            self.editors
                .file_previews
                .push(FilePreviewTab { id, path, revision });
            id
        };
        self.activate_new_primary_tab(id, cx);
    }

    pub(super) fn leave_file_preview(&mut self, cx: &mut Context<Self>) {
        if self.editors.active_file_preview.take().is_some() {
            self.release_working_editor(cx);
            self.epoch += 1;
            self.epochs[Kind::Diff as usize] = self.epoch;
            self.working_diff = None;
            self.diff_open = false;
            self.diff.update(cx, |view, cx| view.clear(cx));
            self.editors.images.clear(cx);
        }
    }

    fn activate_new_primary_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        self.activate_editor_tab(id, cx);
        self.trim_editor_tabs(0, id, cx);
    }

    pub(super) fn activate_editor_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        self.reveal_tab(0, id);
        self.activate_editor_tab_inner(id, cx);
    }

    fn activate_editor_tab_inner(&mut self, id: u64, cx: &mut Context<Self>) {
        self.note_tab_visit(id);
        self.editors.session.waiting_primary = None;
        self.editors.group_focus_pending = None;
        self.comparison_active = false;
        self.epoch += 1;
        self.epochs[Kind::ProjectFile as usize] = self.epoch;
        let resume_commit = self.commit_preview.as_ref().is_some_and(|preview| {
            id == COMMIT_PREVIEW_TAB
                && !preview.active
                && preview.parked.is_some()
                && preview.view.is_none()
        });
        if let Some(preview) = &mut self.commit_preview {
            preview.active = id == COMMIT_PREVIEW_TAB;
        }
        if resume_commit {
            self.retry_commit_preview(cx);
        }
        let working = self
            .editors
            .working_preview
            .as_ref()
            .filter(|_| id == WORKING_PREVIEW_TAB);
        let file_preview = self.editors.file_previews.iter().find(|tab| tab.id == id);
        let revision = file_preview
            .and_then(|tab| tab.revision.as_ref())
            .map(|(_, oid)| oid.clone());
        let preview_path = working.map(|file| file.path.clone()).or_else(|| {
            self.editors
                .file_previews
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| tab.path.clone())
        });
        if let Some(path) = preview_path {
            let working = working.cloned();
            self.editors.editor_focus_pending = working.is_none();
            if self.editors.active_file_preview == Some(id) && self.working_diff == working {
                cx.notify();
                return;
            }
            self.leave_file_preview(cx);
            self.nav.preview = None;
            self.nav.preview_path = None;
            self.editors.active_file_preview = Some(id);
            if let Some(working) = working {
                self.working_diff = Some(working);
                self.diff_open = true;
                self.diff_title = path.to_string_lossy().into_owned().into();
                self.refresh_working_preview(cx);
            } else {
                let target = if let Some(oid) = revision {
                    image_preview_ui::Target::Revision(rustgit_client::image_diff::Source::Blob {
                        path,
                        oid,
                    })
                } else {
                    image_preview_ui::Target::Project(path)
                };
                self.start_image_preview(target, cx);
            }
        } else {
            self.leave_file_preview(cx);
        }
        if id == COMMIT_PREVIEW_TAB {
            self.nav.preview = None;
            self.nav.preview_path = None;
            self.working_diff = None;
            if self.diff_open {
                self.diff.update(cx, |view, cx| view.clear(cx));
            }
            self.diff_open = false;
            self.editors.editor_focus_pending = true;
        } else if let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id) {
            self.nav.preview_path = Some(tab.version.path.clone());
            self.nav.preview = Some(tab.editor.clone());
            self.editors.editor_focus_pending = true;
        } else if let Some(tab) = self.editors.revision_tabs.iter().find(|tab| tab.id == id) {
            self.nav.preview_path = None;
            self.nav.preview = Some(tab.editor.clone());
            self.editors.editor_focus_pending = true;
        } else if id == 0 {
            self.nav.preview = None;
            self.nav.preview_path = None;
            self.diff_open = false;
            self.editors.editor_focus_pending = true;
        } else if self.editors.session.files.contains_key(&id) {
            self.nav.preview = None;
            self.nav.preview_path = None;
            self.diff_open = false;
            self.editors.session.waiting_primary = Some(id);
            self.editors.editor_focus_pending = true;
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("EDITOR active={id} order={:?}", self.editors.order);
        }
        cx.notify();
    }

    fn reorder_editor_tab(&mut self, id: u64, before: Option<u64>, cx: &mut Context<Self>) {
        let order = &mut self.editors.order;
        let Some((source, target)) = tab_move(order.iter().copied(), order.len(), id, before)
        else {
            return;
        };
        order.remove(source);
        order.insert(target, id);
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("EDITOR reordered order={:?}", self.editors.order);
        }
        cx.notify();
    }

    pub(super) fn editor_tab_text_color(&self, path: Option<&Path>) -> u32 {
        let change = path.and_then(|path| {
            self.snapshot
                .changes
                .iter()
                .find(|change| change.path == path)
        });
        match change {
            Some(change) if change.untracked() => 0xd6786e,
            Some(change) if change.one_sided() == Some(rustgit_client::diff::OneSided::Added) => {
                0x6aab73
            }
            Some(change) if change.one_sided() == Some(rustgit_client::diff::OneSided::Removed) => {
                MUTED
            }
            Some(_) => BLUE,
            None => TEXT,
        }
    }

    pub(super) fn editor_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        self.editor_tabs_in_row(self.regular_tab_row(0), cx)
    }

    pub(super) fn pinned_editor_tabs(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.has_pinned_tab_row(0).then(|| {
            let tabs = self.editor_tabs_in_row(TabRow::Pinned, cx);
            self.tab_bar_row(0, TabRow::Pinned, false).child(tabs)
        })
    }

    pub(super) fn measure_primary_tab_row(&self) -> impl IntoElement {
        self.measure_tab_row(0, self.regular_tab_row(0))
    }

    fn editor_tabs_in_row(&self, row: TabRow, cx: &mut Context<Self>) -> AnyElement {
        let preferences = self.editors.tab_preferences;
        let names = self.open_tab_names();
        let items = self.tab_strip_plan(0, row, cx).items(
            self.editors
                .order
                .iter()
                .copied()
                .filter(|&id| id == 0 || preferences.placement != Placement::Hidden)
                .filter(|id| row.contains(self.editors.pinned.contains(id)))
                .map(|id| (id, ())),
        );
        let tabs = items.map(|(item, _)| {
            let id = match item {
                StripItem::Placeholder(before) => {
                    return self.tab_drop_placeholder(0, row, before);
                }
                StripItem::Tab(id) => id,
            };
            let tab = self.editors.tabs.iter().find(|tab| tab.id == id);
            let revision = self.editors.revision_tabs.iter().find(|tab| tab.id == id);
            let preview = self
                .commit_preview
                .as_ref()
                .filter(|_| id == COMMIT_PREVIEW_TAB);
            let file_preview = self.editors.file_previews.iter().find(|tab| tab.id == id);
            let working = self
                .editors
                .working_preview
                .as_ref()
                .map(|file| file.path.as_path())
                .filter(|_| id == WORKING_PREVIEW_TAB);
            let title: SharedString = if let Some(source) = self.editors.session.files.get(&id) {
                editor_session_ui::title(source).into()
            } else if let Some(preview) = preview {
                preview.title.clone()
            } else if let Some(path) = working {
                format!(
                    "Commit: {}",
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                )
                .into()
            } else if let Some(tab) = file_preview {
                let name = tab
                    .path
                    .file_name()
                    .unwrap_or(tab.path.as_os_str())
                    .to_string_lossy();
                if let Some((revision, _)) = &tab.revision {
                    format!("{name} ({})", &revision[..8]).into()
                } else {
                    name.into_owned().into()
                }
            } else if let Some(tab) = revision {
                format!(
                    "{} ({})",
                    tab.path.file_name().unwrap_or_default().to_string_lossy(),
                    &tab.revision[..8]
                )
                .into()
            } else {
                tab.map_or_else(
                    || self.log_tab_title().into(),
                    |tab| {
                        tab.version
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                            .into()
                    },
                )
            };
            let active = if id == 0 {
                self.nav.preview.is_none()
                    && self.editors.session.waiting_primary.is_none()
                    && !self.comparison_active
                    && !self.commit_preview_active()
                    && self.editors.active_file_preview.is_none()
            } else {
                self.editor_active(id)
            };
            let dirty = tab.is_some_and(|tab| tab.dirty);
            let drag = DraggedTab {
                id,
                group: 0,
                title: title.clone(),
            };
            let path = tab
                .map(|tab| tab.version.path.to_string_lossy().into_owned())
                .or_else(|| {
                    revision.map(|tab| format!("{} at {}", tab.path.display(), tab.revision))
                })
                .or_else(|| preview.map(|preview| preview.path.to_string_lossy().into_owned()))
                .or_else(|| working.map(|path| path.to_string_lossy().into_owned()))
                .or_else(|| file_preview.map(|preview| preview.path.to_string_lossy().into_owned()))
                .or_else(|| {
                    self.editors
                        .session
                        .files
                        .get(&id)
                        .map(|source| source.path().to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "Log".into());
            let bounds = if let Some(tab) = tab {
                Some(tab.bounds.clone())
            } else if id == 0 {
                Some(self.editors.log_bounds.clone())
            } else {
                None
            };
            let diagnostics = self.watch_diagnostics;
            let source = self.tab_path(TabTarget::Editor(id));
            let color =
                self.editor_tab_text_color(source.filter(|_| {
                    active && !matches!(id, 0 | COMMIT_PREVIEW_TAB | WORKING_PREVIEW_TAB)
                }));
            let title = self.tab_display_title(source, title, &names);
            let label = editor_tab_strip::Label {
                title,
                icon: (id == 0 || preferences.icons).then(|| match id {
                    0 => "branch",
                    COMMIT_PREVIEW_TAB | WORKING_PREVIEW_TAB => "diff",
                    _ if file_preview.is_some() => "file-image",
                    _ => source.map_or("file", file_icon_name),
                }),
                close: (id != 0 && preferences.close_button != CloseButton::Hidden)
                    .then(|| self.close_tab_control(TabTarget::Editor(id), cx)),
                close_left: preferences.close_button == CloseButton::Left,
                modified: dirty && preferences.mark_modified,
                pinned: self.editors.pinned.contains(&id),
            };
            let view = div()
                .id(("editor-tab", id))
                .block_mouse_except_scroll()
                .flex()
                .items_center()
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(if active { 0x315385 } else { PANEL }))
                .bg(rgb(if active { 0x24395e } else { PANEL }))
                .relative()
                .child(self.measure_tab_slot(0, row, item))
                .child(
                    canvas(
                        move |area, _, _| area,
                        move |area, _, _, _| {
                            if diagnostics
                                && bounds
                                    .is_none_or(|bounds| bounds.replace(Some(area)) != Some(area))
                            {
                                rustgit_client::diagnostic!(
                                    "EDITOR_TAB id={} x={} y={} width={} height={}",
                                    id,
                                    f32::from(area.origin.x),
                                    f32::from(area.origin.y),
                                    f32::from(area.size.width),
                                    f32::from(area.size.height)
                                );
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .text_color(rgb(color))
                .when(preferences.tooltips, |tab| {
                    tab.tooltip(move |_, cx| cx.new(|_| Hint(path.clone().into())).into())
                })
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if !matches!(event, ClickEvent::Mouse(_)) {
                        return;
                    }
                    this.activate_editor_tab(id, cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if id == COMMIT_PREVIEW_TAB {
                            this.close_commit_preview(cx);
                        } else if id != 0 {
                            this.close_editor_tab(id, cx);
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_tab_context(TabTarget::Editor(id), event.position, window, cx);
                    }),
                )
                .on_drag(drag, self.editor_tab_drag_start());
            editor_tab_strip::Slot {
                view,
                label: Some(label),
                width: px(if matches!(id, COMMIT_PREVIEW_TAB | WORKING_PREVIEW_TAB) {
                    310.
                } else {
                    240.
                }),
            }
        });
        editor_tab_strip::render(
            row,
            tabs,
            ("editor-tabs", row as usize).into(),
            &self.editors.tab_scroll,
            "editor-tabs-scrollbar",
        )
    }

    pub(super) fn editor_tab_placement(&self) -> Placement {
        self.editors.tab_preferences.placement
    }

    fn close_tab_control(&self, target: TabTarget, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("close-editor-tab")
            .size(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(MUTED))
            .hover(|view| view.bg(rgb(0x43454a)).text_color(rgb(TEXT)))
            .child(icon("close").size(px(12.)))
            .when(self.editors.tab_preferences.tooltips, |view| {
                view.tooltip(|_, cx| cx.new(|_| Hint("Close (Ctrl+F4)".into())).into())
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !matches!(event, ClickEvent::Mouse(_)) {
                    return;
                }
                cx.stop_propagation();
                match target {
                    TabTarget::Editor(COMMIT_PREVIEW_TAB) => this.close_commit_preview(cx),
                    TabTarget::Editor(id) => this.close_editor_tab(id, cx),
                    TabTarget::Group(group, id) => this.close_group_tab(group, id, window, cx),
                    TabTarget::Comparison => {}
                }
            }))
    }

    pub(super) fn active_markdown(
        &self,
    ) -> Option<(u64, markdown_ui::Mode, Entity<Editor>, PathBuf)> {
        let tab = self.editors.tabs.iter().find(|tab| {
            self.editor_active(tab.id) && markdown_ui::is_markdown(&tab.version.path)
        })?;
        Some((
            tab.id,
            tab.markdown,
            tab.editor.clone(),
            tab.version.path.clone(),
        ))
    }

    pub(super) fn set_markdown_mode(
        &mut self,
        id: u64,
        mode: markdown_ui::Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.editors.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.markdown = mode;
            if mode == markdown_ui::Mode::Preview {
                window.focus(&self.focus);
            } else {
                window.focus(&tab.editor.read(cx).focus);
            }
            if self.watch_diagnostics {
                rustgit_client::diagnostic!("MARKDOWN mode={mode:?} tab={id}");
            }
            cx.notify();
        }
    }

    pub(super) fn prepare_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self
            .nav
            .preview
            .as_ref()
            .filter(|_| !self.comparison_active)
            .filter(|_| {
                !self
                    .active_markdown()
                    .is_some_and(|(_, mode, _, _)| mode == markdown_ui::Mode::Preview)
            })
            .map(Entity::entity_id);
        for editor in self
            .editors
            .tabs
            .iter()
            .map(|tab| &tab.editor)
            .chain(self.editors.revision_tabs.iter().map(|tab| &tab.editor))
            .filter(|editor| Some(editor.entity_id()) != visible)
        {
            editor.update(cx, |editor, _| editor.suspend_rendering());
        }
        if !self.diff_open
            || self.comparison_active
            || self.commit_preview_active()
            || self.nav.preview.is_some()
        {
            self.diff.update(cx, |view, cx| view.suspend(cx));
        }
        if !self.commit_preview_active()
            && let Some(preview) = self.commit_preview.as_mut()
            && let Some(view) = preview.view.as_ref()
        {
            let parked = view.update(cx, |view, cx| {
                view.suspend(cx);
                view.park_text(cx)
            });
            if let Some(position) = parked {
                preview.parked = Some(position);
                preview.view = None;
            }
        }
        if !self.comparison_active
            && let Some(comparison) = &self.comparison
        {
            comparison.update(cx, |view, cx| view.suspend_preview(cx));
        }
        if self.editors.editor_focus_pending && self.editors.pending.is_none() {
            self.editors.editor_focus_pending = false;
            if let Some(editor) = &self.nav.preview
                && !self
                    .active_markdown()
                    .is_some_and(|(_, mode, _, _)| mode == markdown_ui::Mode::Preview)
            {
                window.focus(&editor.read(cx).focus);
            } else {
                window.focus(&self.focus);
            }
        }
        self.prepare_group_editors(None, window, cx);
        self.finish_search_jump(window, cx);
        self.restore_session_windows(window, cx);
        self.prepare_editor_session(cx);
        self.prepare_markdown(cx);
    }

    pub(super) fn search_open_documents(
        &self,
        cx: &App,
    ) -> rustgit_client::project_search::OpenDocuments {
        self.editors
            .tabs
            .iter()
            .filter(|tab| tab.dirty)
            .map(|tab| (tab.version.path.clone(), tab.editor.read(cx).snapshot()))
            .collect()
    }

    pub(super) fn search_open_paths(&self) -> std::collections::HashSet<PathBuf> {
        self.editors
            .tabs
            .iter()
            .map(|tab| tab.version.path.clone())
            .collect()
    }

    pub(super) fn project_search_seed(&self, cx: &App) -> String {
        let Some(editor) = self.nav.preview.as_ref() else {
            return String::new();
        };
        let editor = editor.read(cx);
        let text = editor.text();
        text.get(editor.selection_state().range)
            .filter(|text| text.len() <= 4096 && !text.contains('\n'))
            .unwrap_or_default()
            .to_owned()
    }

    pub(super) fn search_module_directory(&self) -> Option<PathBuf> {
        let tab = self
            .editors
            .tabs
            .iter()
            .find(|tab| self.editor_active(tab.id))?;
        if tab.version.path.components().count() > 1 {
            tab.version
                .path
                .components()
                .next()
                .map(|part| PathBuf::from(part.as_os_str()))
        } else {
            None
        }
    }

    pub(super) fn replace_open_search_match(
        &mut self,
        edit: &rustgit_client::project_search::Edit,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Option<Result<(), rustgit_client::git::GitError>> {
        use rustgit_client::git::GitError;
        let tab = self
            .editors
            .tabs
            .iter()
            .find(|tab| rustgit_client::navigation::same_path(&tab.version.path, &edit.path))?;
        if self.has_editor_conflict()
            || self.editors.pending.is_some()
            || self.editors.saving == Some(tab.id)
        {
            return Some(Err(GitError(
                "Finish the current file operation first.".into(),
            )));
        }
        let (id, dirty, editor) = (tab.id, tab.dirty, tab.editor.clone());
        let revision = editor.read(cx).revision();
        let result = editor.update(cx, |editor, cx| {
            editor.replace_search_matches(edit, replacement, cx)
        });
        if result.is_ok()
            && !dirty
            && editor.read(cx).revision() != revision
            && !self.editors.save_queue.contains(&id)
        {
            self.editors.save_queue.push_back(id);
        }
        Some(result)
    }

    pub(super) fn jump_to_search_result(
        &mut self,
        path: PathBuf,
        fingerprint: [u8; 32],
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.repo.is_none() {
            return;
        }
        self.editors.search_jump = Some(SearchJump {
            path: path.clone(),
            fingerprint,
            range,
        });
        self.request(Request::ProjectFile(path), cx);
        cx.notify();
    }

    pub(super) fn keep_search_jump_for(&mut self, path: Option<&Path>) {
        if self.editors.search_jump.as_ref().is_some_and(|jump| {
            path.is_none_or(|path| !rustgit_client::navigation::same_path(&jump.path, path))
        }) {
            self.editors.search_jump = None;
        }
    }

    fn finish_search_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(jump) = self.editors.search_jump.as_ref() else {
            return;
        };
        let Some(tab) = self
            .editors
            .tabs
            .iter_mut()
            .find(|tab| rustgit_client::navigation::same_path(&tab.version.path, &jump.path))
        else {
            return;
        };
        let primary = self
            .nav
            .preview
            .as_ref()
            .filter(|editor| *editor == &tab.editor)
            .cloned();
        let preview_only = primary.is_some() && tab.markdown == markdown_ui::Mode::Preview;
        if preview_only {
            tab.markdown = markdown_ui::Mode::Source;
        }
        let id = tab.id;
        let Some(target) = primary.or_else(|| self.selected_group_file_view(id)) else {
            return;
        };
        let jump = self.editors.search_jump.take().unwrap();
        if rustgit_client::editor_file::hash(&target.read(cx).text()) != jump.fingerprint {
            self.report_push_error("The search result changed. Search again.".into(), cx);
            return;
        }
        target.update(cx, |editor, cx| {
            editor.select_range(jump.range, cx);
            if preview_only {
                window.focus(&editor.focus);
            }
        });
    }

    pub(super) fn guard_editors(&mut self, after: After, cx: &mut Context<Self>) -> bool {
        if self.has_editor_conflict() || self.editors.pending.is_some() {
            return false;
        }
        if self.editors.saving.is_some() || self.editors.tabs.iter().any(|tab| tab.dirty) {
            self.editors.pending_file.take();
            self.editors.pending = Some(after);
            for tab in &self.editors.tabs {
                tab.editor
                    .update(cx, |editor, _| editor.set_read_only(true));
            }
            self.save_all_editors(false, cx);
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn close_editor_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if id == 0 {
            return;
        }
        if self.has_editor_conflict()
            || self.editors.pending.is_some()
            || !self.editors.order.contains(&id)
        {
            return;
        }
        if self.editors.groups.contains_tab(id) {
            self.hide_editor_tab(id, cx);
            return;
        }
        self.remember_closed_tab(id);
        self.hide_editor_tab(id, cx);
        self.editors.session.forget(id);
        if id == WORKING_PREVIEW_TAB {
            self.editors.working_preview = None;
            return;
        }
        self.editors.file_previews.retain(|tab| tab.id != id);
        if self.editors.revision_tabs.iter().any(|tab| tab.id == id) {
            self.editors.revision_tabs.retain(|tab| tab.id != id);
            return;
        }
        if let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id) {
            self.editors.closed.push_back(id);
            tab.bounds.set(None);
            tab.editor
                .update(cx, |editor, _| editor.suspend_rendering());
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "EDITOR cached id={} dirty={} cached={} bytes={} capacity_bytes={}",
                id,
                self.editors
                    .tabs
                    .iter()
                    .any(|tab| tab.id == id && tab.dirty),
                self.editors.tabs.len(),
                self.editors.budget.used(),
                self.editors
                    .tabs
                    .iter()
                    .map(|tab| tab.editor.read(cx).snapshot().capacity())
                    .sum::<usize>()
            );
        }
        self.trim_closed_documents(cx);
    }

    fn trim_closed_documents(&mut self, cx: &mut Context<Self>) {
        const CACHE_COUNT: usize = 6;
        const CACHE_BYTES: usize = 6 * 1024 * 1024;
        let mut count = 0;
        let mut bytes = 0;
        let mut evict = Vec::new();
        for &id in self.editors.closed.iter().rev() {
            if self.editors.saving == Some(id) || self.editors.working_editor == Some(id) {
                continue;
            }
            if let Some(tab) = self
                .editors
                .tabs
                .iter()
                .find(|tab| tab.id == id && !tab.dirty)
            {
                let retained = tab.editor.read(cx).retained_document_bytes();
                if count == CACHE_COUNT || bytes + retained > CACHE_BYTES {
                    evict.push(id);
                } else {
                    count += 1;
                    bytes += retained;
                }
            }
        }
        for id in evict {
            self.evict_closed_editor(id, cx);
        }
    }

    fn restore_closed_view(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.editors.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        let index = self
            .editors
            .closed_views
            .iter()
            .position(|(path, _, _)| *path == tab.version.path);
        let Some((path, view, mode)) = index.and_then(|i| self.editors.closed_views.remove(i))
        else {
            return;
        };
        tab.markdown = mode;
        tab.editor
            .update(cx, |editor, _| editor.restore_session_view(view));
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("EDITOR restored evicted id={id} path={path:?}");
        }
    }

    fn evict_closed_editor(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id) {
            if self.editors.closed_views.len() == 32 {
                self.editors.closed_views.pop_front();
            }
            self.editors.closed_views.push_back((
                tab.version.path.clone(),
                tab.editor.read(cx).session_view(),
                tab.markdown,
            ));
        }
        self.remove_editor_tab(id, cx);
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "EDITOR evicted id={id} cached={}",
                self.editors.tabs.len()
            );
        }
    }

    fn hide_editor_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        self.editors.pinned.remove(&id);
        let active = self.editor_active(id);
        let next = active.then(|| {
            tab_after_close(
                self.editors.tab_preferences.after_close,
                &self.editors.recent_tabs,
                self.editors.order.iter().copied().filter(|&id| id != 0),
                id,
            )
            .unwrap_or(0)
        });
        self.editors.order.retain(|&item| item != id);
        if let Some(next) = next {
            self.nav.preview = None;
            self.nav.preview_path = None;
            self.activate_editor_tab(next, cx);
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("EDITOR closed id={id} order={:?}", self.editors.order);
        }
        cx.notify();
    }

    fn remove_editor_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        self.editors.recent_tabs.retain(|&tab| tab != id);
        self.forget_group_tab(id, cx);
        if self.editors.working_editor == Some(id) {
            self.editors.working_editor = None;
            self.editors.working_view = None;
        }
        if self.editors.order.contains(&id) {
            self.hide_editor_tab(id, cx);
        }
        self.editors.tabs.retain(|tab| tab.id != id);
        self.editors.closed.retain(|&item| item != id);
        self.editors.refresh_queue.retain(|&item| item != id);
        self.editors.save_queue.retain(|&item| item != id);
        self.sync_editor_watch();
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "EDITOR forgotten id={id} cached={}",
                self.editors.tabs.len()
            );
        }
    }

    fn note_tab_visit(&mut self, id: u64) {
        if id != 0 && self.editors.recent_tabs.last() != Some(&id) {
            self.editors.recent_tabs.retain(|&tab| tab != id);
            self.editors.recent_tabs.push(id);
        }
    }

    pub(super) fn save_editor(&mut self, _: &SaveFile, _: &mut Window, cx: &mut Context<Self>) {
        let id = self
            .editors
            .tabs
            .iter()
            .find(|tab| self.editor_active(tab.id))
            .map(|tab| tab.id);
        if let Some(id) = id
            && self.watch_diagnostics
            && let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id)
        {
            let selection = tab.editor.read(cx).selection_state();
            rustgit_client::diagnostic!(
                "EDITOR_STATE id={} caret={} selection={}..{} anchor={}",
                id,
                selection.caret,
                selection.range.start,
                selection.range.end,
                selection.anchor
            );
        }
        self.save_all_editors(false, cx);
    }

    pub(super) fn save_all_editors(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if automatic
            && (self.commit_context.confirmation.is_some()
                || self.editors.pending.is_some()
                || self.has_editor_conflict()
                || self.progress.read(cx).blocks_close()
                || matches!(self.popup, Some(Popup::Settings | Popup::NavigationForm)))
        {
            return;
        }
        if self.editors.saving.is_none() && self.editors.save_queue.is_empty() {
            self.editors.save_error = None;
        }
        for tab in &self.editors.tabs {
            if tab.dirty
                && (self.editors.saving != Some(tab.id)
                    || tab.editor.read(cx).revision() != self.editors.saving_revision)
                && !self.editors.save_queue.contains(&tab.id)
            {
                self.editors.save_queue.push_back(tab.id);
            }
        }
        if self.watch_diagnostics && !self.editors.save_queue.is_empty() {
            rustgit_client::diagnostic!(
                "EDITOR_SAVE_ALL automatic={} queued={:?}",
                automatic,
                self.editors.save_queue
            );
        }
        self.flush_editor_saves(cx);
    }

    pub(super) fn flush_editor_saves(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editors.saving.is_some() || self.has_editor_conflict() {
            return;
        }
        while let Some(id) = self.editors.save_queue.pop_front() {
            if self
                .editors
                .tabs
                .iter()
                .any(|tab| tab.id == id && tab.dirty)
            {
                if !self.save_editor_id(id, cx) {
                    self.editors.save_queue.push_front(id);
                    self.retry_editor_saves(cx);
                }
                break;
            }
        }
    }

    fn retry_editor_saves(&mut self, cx: &mut Context<Self>) {
        if self.editors.save_retry.is_some() {
            return;
        }
        self.editors.save_retry = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(50))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.editors.save_retry.take();
                this.flush_editor_saves(cx);
            });
        }));
    }

    fn save_editor_id(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if self.busy || self.editors.saving.is_some() || self.has_editor_conflict() {
            return false;
        }
        let Some(tab) = self
            .editors
            .tabs
            .iter()
            .find(|tab| tab.id == id && tab.dirty)
        else {
            return true;
        };
        let request = Request::SaveProjectFile(tab.version.clone(), tab.editor.read(cx).snapshot());
        self.editors.saving_revision = tab.editor.read(cx).revision();
        self.editors.saving = Some(id);
        let before = self.epoch;
        self.request(request, cx);
        if self.epoch == before {
            self.editors.saving = None;
            return false;
        }
        true
    }

    pub(super) fn editor_saved(&mut self, version: Arc<Version>, cx: &mut Context<Self>) {
        let id = self.editors.saving.take();
        if let Some(tab) = self.editors.tabs.iter_mut().find(|tab| Some(tab.id) == id) {
            tab.dirty = !version.matches_text(&tab.editor.read(cx).text());
            tab.version = version;
            if self.editors.closed.contains(&tab.id) {
                tab.editor
                    .update(cx, |editor, _| editor.compact_cached_text());
            }
            if self.watch_diagnostics {
                rustgit_client::diagnostic!("EDITOR saved id={} dirty={}", tab.id, tab.dirty);
            }
        }
        if let Some(id) = id
            && self.unused_preview_editor(id)
        {
            self.remove_editor_tab(id, cx);
        }
        if let Some(error) = &self.editors.save_error {
            self.status = error.clone();
            self.error = true;
        } else {
            self.status = "File saved.".into();
            self.error = false;
            self.operation_feedback = None;
        }
        self.retry_pending_editor_file(cx);
        self.trim_closed_documents(cx);
        if self.editors.pending.is_none() && self.editors.save_queue.is_empty() {
            self.request(Request::Status, cx);
        }
        cx.notify();
    }

    pub(super) fn finish_editor_saves(&mut self, cx: &mut Context<Self>) {
        if self.busy
            || self.editors.saving.is_some()
            || !self.editors.save_queue.is_empty()
            || self.has_editor_conflict()
        {
            return;
        }
        if self.editors.pending.is_some() && self.editors.tabs.iter().any(|tab| tab.dirty) {
            if self.editors.save_error.is_none() {
                self.save_all_editors(false, cx);
            }
            return;
        }
        if let Some(after) = self.editors.pending.take() {
            for tab in &self.editors.tabs {
                tab.editor
                    .update(cx, |editor, _| editor.set_read_only(false));
            }
            self.resume_editor_action(after, cx);
        }
    }

    fn resume_editor_action(&mut self, after: After, cx: &mut Context<Self>) {
        match after {
            After::Open(path) => self.request(Request::Open(path), cx),
            After::CloseWindow => {
                if self.save_draft_before_close(cx) {
                    let window = self.main_window;
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                    });
                }
            }
        }
    }

    pub(super) fn editor_save_failed(&mut self, cx: &mut Context<Self>) {
        self.editors.saving = None;
        self.abort_editor_leave(cx);
        if self.editors.save_queue.is_empty() {
            self.editors.pending_file.take();
        }
    }

    fn abort_editor_leave(&mut self, cx: &mut Context<Self>) {
        if self.editors.pending.take().is_some() {
            for tab in &self.editors.tabs {
                tab.editor
                    .update(cx, |editor, _| editor.set_read_only(false));
            }
        }
    }

    pub(super) fn editor_save_error(&mut self, error: String) {
        self.editors.save_error.get_or_insert(error);
    }

    pub(super) fn set_editor_watcher(&mut self, watcher: Option<watch::Files>) {
        self.editors.watcher = watcher;
        self.sync_editor_watch();
    }

    fn sync_editor_watch(&self) {
        if let (Some(watcher), Some(repo)) = (&self.editors.watcher, &self.repo) {
            watcher.set(
                self.editors
                    .tabs
                    .iter()
                    .map(|tab| repo.root.join(&tab.version.path)),
            );
        }
    }

    pub(super) fn queue_editor_paths(&mut self, paths: &[PathBuf]) {
        let Some(repo) = &self.repo else {
            return;
        };
        for tab in &self.editors.tabs {
            if paths.iter().any(|path| {
                rustgit_client::navigation::same_path(path, &repo.root.join(&tab.version.path))
            }) && !self.editors.refresh_queue.contains(&tab.id)
            {
                self.editors.refresh_queue.push_back(tab.id);
            }
        }
    }

    pub(super) fn queue_all_editors(&mut self) {
        for tab in &self.editors.tabs {
            if !self.editors.refresh_queue.contains(&tab.id) {
                self.editors.refresh_queue.push_back(tab.id);
            }
        }
    }

    pub(super) fn invalidate_editor_refresh(&mut self) {
        if let Some((id, _)) = self.editors.refreshing.take()
            && !self.editors.refresh_queue.contains(&id)
        {
            self.editors.refresh_queue.push_front(id);
        }
    }

    pub(super) fn flush_editor_refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy
            || self.editors.refreshing.is_some()
            || self.editors.pending.is_some()
            || self.has_editor_conflict()
        {
            return;
        }
        while let Some(id) = self.editors.refresh_queue.pop_front() {
            let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id) else {
                continue;
            };
            let version = tab.version.clone();
            let before = self.epoch;
            self.request(Request::RefreshEditor(id, version.clone()), cx);
            if self.epoch == before {
                self.editors.refresh_queue.push_front(id);
            } else {
                self.editors.refreshing = Some((id, version));
            }
            break;
        }
    }

    pub(super) fn receive_editor_refresh(
        &mut self,
        id: u64,
        expected: Arc<Version>,
        result: Result<rustgit_client::editor_file::Update, rustgit_client::git::GitError>,
        cx: &mut Context<Self>,
    ) {
        self.editors.refreshing = None;
        let Some(tab) = self
            .editors
            .tabs
            .iter_mut()
            .find(|tab| tab.id == id && Arc::ptr_eq(&tab.version, &expected))
        else {
            if self.watch_diagnostics {
                rustgit_client::diagnostic!("EDITOR_REFRESH skipped id={id}");
            }
            return;
        };
        use rustgit_client::editor_file::Update;
        match result {
            Ok(Update::Unchanged) => {
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!("EDITOR_REFRESH unchanged id={id}");
                }
            }
            Ok(Update::Missing) => {
                if !tab.dirty {
                    self.remove_editor_tab(id, cx);
                }
            }
            Ok(Update::Changed(file)) => {
                if tab.dirty {
                    self.editors.conflict = Some(super::file_conflict_ui::Data {
                        id,
                        expected,
                        disk: Arc::new(file.version),
                    });
                    if self.watch_diagnostics {
                        rustgit_client::diagnostic!("EDITOR_CONFLICT queued id={id}");
                    }
                    self.abort_editor_leave(cx);
                    cx.notify();
                    return;
                }
                let same = file.version.text_hash == tab.version.text_hash;
                if !same
                    && !tab
                        .editor
                        .update(cx, |editor, cx| editor.reload_file(file.text, cx))
                {
                    return;
                }
                tab.version = Arc::new(file.version);
                tab.revision = tab.editor.read(cx).revision();
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!(
                        "EDITOR_REFRESH changed id={id} text_changed={} bytes={}",
                        !same,
                        tab.editor.read(cx).text().len()
                    );
                }
                cx.notify();
            }
            Err(error) => self.report_push_error(
                format!(
                    "Cannot reload {}: {error}. The current text remains open.",
                    expected.path.display()
                ),
                cx,
            ),
        }
    }

    pub(super) fn has_editor_conflict(&self) -> bool {
        self.editors.conflict.is_some()
            || self.editors.conflict_opening
            || self.editors.conflict_window.is_some()
    }

    pub(super) fn present_editor_conflict(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.editors.pending.is_some()
            || self.editors.conflict_opening
            || self.editors.conflict_window.is_some()
            || self.popup.is_some()
            || !super::file_conflict_ui::owner_enabled(window)
        {
            return;
        }
        let Some(data) = self.editors.conflict.take() else {
            return;
        };
        self.editors.conflict_opening = true;
        cx.defer_in(window, move |this, window, cx| {
            this.editors.conflict_opening = false;
            if !super::file_conflict_ui::owner_enabled(window) {
                this.editors.conflict = Some(data);
                cx.notify();
                return;
            }
            let valid = this
                .editors
                .tabs
                .iter()
                .any(|tab| tab.id == data.id && Arc::ptr_eq(&tab.version, &data.expected));
            if !valid {
                this.flush_editor_refresh(cx);
                return;
            }
            this.dismiss_copy_paths(cx);
            let path = this
                .repo
                .as_ref()
                .expect("the editor repository")
                .root
                .join(&data.expected.path);
            match super::file_conflict_ui::open(data, path, window, cx) {
                Ok(dialog) => this.editors.conflict_window = Some(dialog),
                Err(error) => {
                    this.report_push_error(format!("Cannot open File Cache Conflict: {error}"), cx)
                }
            }
        });
    }

    pub(super) fn keep_editor_memory(
        &mut self,
        data: super::file_conflict_ui::Data,
        cx: &mut Context<Self>,
    ) {
        self.editors.conflict_window = None;
        if let Some(tab) = self
            .editors
            .tabs
            .iter_mut()
            .find(|tab| tab.id == data.id && Arc::ptr_eq(&tab.version, &data.expected))
        {
            tab.version = data.disk;
            tab.dirty = !tab.version.matches_text(&tab.editor.read(cx).text());
            tab.revision = tab.editor.read(cx).revision();
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "EDITOR_CONFLICT keep id={} dirty={}",
                    data.id,
                    tab.dirty
                );
            }
            if !self.editors.refresh_queue.contains(&data.id) {
                self.editors.refresh_queue.push_back(data.id);
            }
        }
        self.flush_editor_refresh(cx);
        cx.notify();
    }

    pub(super) fn editor_conflict_closed(&mut self, cx: &mut Context<Self>) {
        self.editors.conflict_window = None;
        self.flush_editor_refresh(cx);
        cx.notify();
    }

    pub(super) fn load_editor_conflict(
        &mut self,
        id: u64,
        version: Arc<Version>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy || self.editors.conflict_window.is_none() {
            return false;
        }
        let before = self.epoch;
        self.request(Request::ReloadEditor(id, version), cx);
        self.epoch != before
    }

    pub(super) fn request_editor_conflict_diff(
        &mut self,
        id: u64,
        disk: Arc<Version>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.editors.tabs.iter().find(|tab| tab.id == id) else {
            return false;
        };
        let memory = tab.editor.read(cx).snapshot();
        let revision = tab.editor.read(cx).revision();
        let before = self.epoch;
        self.request(
            Request::EditorConflictDiff(id, disk.path.clone(), memory, revision),
            cx,
        );
        self.epoch != before
    }

    pub(super) fn receive_editor_conflict_diff(
        &mut self,
        id: u64,
        revision: u64,
        document: Result<
            (Option<Loaded>, rustgit_client::diff_scroll::Comparison),
            rustgit_client::git::GitError,
        >,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.editors.conflict_window {
            let _ = handle.update(cx, |dialog, _, cx| {
                dialog.receive_diff(id, revision, document, cx)
            });
        }
    }

    pub(super) fn editor_conflict_document(
        &self,
        id: u64,
        expected: &Arc<Version>,
        cx: &App,
    ) -> Option<crate::input::DocumentHandle> {
        self.editors
            .tabs
            .iter()
            .find(|tab| tab.id == id && Arc::ptr_eq(&tab.version, expected))
            .map(|tab| tab.editor.read(cx).document())
    }

    pub(super) fn refresh_editor_conflict_diff(
        &mut self,
        id: u64,
        disk: Arc<String>,
        memory: Arc<String>,
        revision: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self.epoch;
        self.request(
            Request::RefreshEditorConflictDiff(id, disk, memory, revision),
            cx,
        );
        self.epoch != before
    }

    pub(super) fn cancel_editor_conflict_diff(&mut self) {
        self.epoch += 1;
        self.epochs[Kind::EditorConflictDiff as usize] = self.epoch;
        self.worker.cancel_editor_conflict_diff(self.epoch);
    }

    pub(super) fn receive_editor_reload(
        &mut self,
        id: u64,
        expected: Arc<Version>,
        file: Result<Loaded, rustgit_client::git::GitError>,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self.editors.conflict_window else {
            return;
        };
        let Some(tab) = self
            .editors
            .tabs
            .iter_mut()
            .find(|tab| tab.id == id && Arc::ptr_eq(&tab.version, &expected))
        else {
            let _ = handle.update(cx, |dialog, window, cx| {
                dialog.loaded(id, Err(rustgit_client::git::GitError(
                    "The open file changed while loading. Close this question and review the file again.".into()
                )), window, cx);
            });
            return;
        };
        let outcome = file.and_then(|file| {
            if !tab
                .editor
                .update(cx, |editor, cx| editor.reload_file(file.text, cx))
            {
                return Err(rustgit_client::git::GitError(
                    "The file cannot replace the current text within the editor limit.".into(),
                ));
            }
            tab.version = Arc::new(file.version);
            tab.revision = tab.editor.read(cx).revision();
            tab.dirty = false;
            Ok(())
        });
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("EDITOR_CONFLICT load id={id} success={}", outcome.is_ok());
        }
        if outcome.is_ok() && !self.editors.refresh_queue.contains(&id) {
            self.editors.refresh_queue.push_back(id);
        }
        if outcome.is_ok() {
            self.error = false;
            self.status.clear();
            self.operation_feedback = None;
        }
        let _ = handle.update(cx, |dialog, window, cx| {
            dialog.loaded(id, outcome, window, cx)
        });
    }

    pub(super) fn close_file_action(
        &mut self,
        _: &CloseFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_focused_group_tab(window, cx) {
            return;
        }
        if self.commit_preview_active() {
            self.close_commit_preview(cx);
        } else if let Some(id) = self
            .editors
            .order
            .iter()
            .copied()
            .find(|&id| self.editor_active(id))
        {
            self.close_editor_tab(id, cx);
        } else {
            self.close_diff(&CloseDiff, window, cx);
        }
    }

    pub(super) fn cycle_editor(
        &mut self,
        direction: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editors.pending.is_some() {
            return;
        }
        if self.cycle_group_tab(direction, window, cx) {
            return;
        }
        let active = self
            .editors
            .order
            .iter()
            .position(|&id| self.editor_active(id))
            .unwrap_or_else(|| {
                self.editors
                    .order
                    .iter()
                    .position(|&id| id == 0)
                    .unwrap_or(0)
            });
        let next =
            (active as isize + direction).rem_euclid(self.editors.order.len() as isize) as usize;
        self.activate_editor_tab(self.editors.order[next], cx);
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    pub(super) fn fixture(prefix: &str) -> rustgit_client::git::Repository {
        let root = std::env::temp_dir().join(format!(
            "rustgit-{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        rustgit_client::git::Repository { root }
    }

    #[gpui::test]
    fn commit_diff_tab_survives_return_to_log_and_closes_independently(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, window, cx| {
                client.open_commit_preview("a".repeat(40), "src/main.rs".into(), cx);
                assert_eq!(client.editors.order, [0, COMMIT_PREVIEW_TAB]);
                assert!(client.commit_preview_active());
                let epoch = client.epochs[Kind::CommitPreview as usize];
                client.activate_editor_tab(0, cx);
                assert!(!client.commit_preview_active());
                client.accept(
                    Event {
                        epoch,
                        kind: Kind::CommitPreview,
                        result: Ok(Response::CommitPreview(Default::default())),
                    },
                    window,
                    cx,
                );
                assert!(!client.commit_preview_active());
                assert!(client.commit_preview.as_ref().unwrap().view.is_some());
                client.activate_editor_tab(COMMIT_PREVIEW_TAB, cx);
                assert!(client.commit_preview_active());
                client.close_commit_preview(cx);
                assert_eq!(client.editors.order, [0]);
                assert!(client.commit_preview.is_none());
            })
            .unwrap();
    }

    #[gpui::test]
    fn changes_replace_the_diff_in_one_overview_tab(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, cx| {
                client.open_working_preview(
                    WorkingFile {
                        path: "deleted.png".into(),
                        untracked: false,
                    },
                    cx,
                );
                client.open_working_preview(
                    WorkingFile {
                        path: "added.txt".into(),
                        untracked: false,
                    },
                    cx,
                );
                assert_eq!(client.editors.order, [0, WORKING_PREVIEW_TAB]);
                assert_eq!(
                    client.working_diff.as_ref().map(|file| file.path.as_path()),
                    Some(Path::new("added.txt"))
                );

                client.activate_editor_tab(0, cx);
                assert!(!client.editor_active(WORKING_PREVIEW_TAB));
                client.activate_editor_tab(WORKING_PREVIEW_TAB, cx);
                assert_eq!(
                    client.working_diff.as_ref().map(|file| file.path.as_path()),
                    Some(Path::new("added.txt"))
                );

                client.close_editor_tab(WORKING_PREVIEW_TAB, cx);
                assert_eq!(client.editors.order, [0]);
                assert!(client.working_diff.is_none());
            })
            .unwrap();
    }

    #[gpui::test]
    fn commit_details_distinguish_loading_empty_and_failed_reads(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, window, cx| {
                client.selection = Some(Commit {
                    id: "a".repeat(40),
                    ..Default::default()
                });
                client.epochs[Kind::Selection as usize] = 2;
                client.commit_files_state = CommitFilesState::Loading(2);
                client.accept(
                    Event {
                        epoch: 1,
                        kind: Kind::Selection,
                        result: Ok(Response::Files(vec![rustgit_client::git::CommitFile {
                            path: "old".into(),
                            status: b'A',
                        }])),
                    },
                    window,
                    cx,
                );
                assert_eq!(client.commit_files_message(), Some("Loading changes…"));
                assert!(client.files.is_empty());
                client.accept(
                    Event {
                        epoch: 2,
                        kind: Kind::Selection,
                        result: Ok(Response::Files(Vec::new())),
                    },
                    window,
                    cx,
                );
                assert_eq!(client.commit_files_message(), Some("No changes"));
                client.commit_files_state = CommitFilesState::Loading(2);
                client.accept(
                    Event {
                        epoch: 2,
                        kind: Kind::Selection,
                        result: Err(rustgit_client::git::GitError("fixture error".into())),
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    client.commit_files_message(),
                    Some("Could not load changes")
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn closed_dirty_document_keeps_state_and_aborts_failed_leave(cx: &mut TestAppContext) {
        let repo = fixture("closed-dirty");
        std::fs::write(repo.root.join("file.txt"), "original").unwrap();
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        let editor = window
            .update(cx, |client, window, cx| {
                client.busy = true;
                client.receive_editor_file(repo.editor_file("file.txt".as_ref()).unwrap(), cx);
                let editor = client.editors.tabs[0].editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(Some(0..0), "new ", window, cx)
                });
                editor
            })
            .unwrap();
        cx.run_until_parked();
        let text = editor.read_with(cx, |editor, _| editor.snapshot());
        let selection = editor.read_with(cx, |editor, _| editor.selection_state());
        window
            .update(cx, |client, window, cx| {
                client.close_editor_tab(1, cx);
                assert_eq!(client.editors.order, [0]);
                assert_eq!(client.editors.closed, [1]);
                assert!(client.editors.tabs[0].dirty);
                assert!(client.activate_existing_file("file.txt".as_ref(), cx));
                assert_eq!(client.editors.order, [0, 1]);
                assert_eq!(
                    client.editors.tabs[0].editor.entity_id(),
                    editor.entity_id()
                );
                assert!(Arc::ptr_eq(&text, &editor.read(cx).snapshot()));
                assert_eq!(selection, editor.read(cx).selection_state());
                client.close_editor_tab(1, cx);
                assert!(!client.guard_editors(After::CloseWindow, cx));
                assert_eq!(client.editors.save_queue, [1]);
                editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(None, "blocked", window, cx)
                });
                assert_eq!(editor.read(cx).snapshot().as_str(), "new original");
                client.editor_save_failed(cx);
                assert!(client.editors.pending.is_none());
                editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(None, "resumed", window, cx)
                });
                assert!(editor.read(cx).snapshot().contains("resumed"));
                assert_eq!(
                    std::fs::read_to_string(repo.root.join("file.txt")).unwrap(),
                    "original"
                );
            })
            .unwrap();
        std::fs::remove_file(repo.root.join("file.txt")).unwrap();
        std::fs::remove_dir(repo.root).unwrap();
    }

    #[gpui::test]
    fn closed_clean_documents_release_the_text_budget_for_new_files(cx: &mut TestAppContext) {
        let repo = fixture("closed-budget");
        for file in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(repo.root.join(file), "text").unwrap();
        }
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, cx| {
                client.busy = true;
                client.editors.budget = rustgit_client::editor_file::Budget::new(8);
                for file in ["a.txt", "b.txt"] {
                    client.receive_editor_file(repo.editor_file(file.as_ref()).unwrap(), cx);
                }
                client.close_editor_tab(1, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |client, _, cx| {
                client.receive_editor_file(repo.editor_file("c.txt".as_ref()).unwrap(), cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        window
            .update(cx, |client, _, _| {
                assert_eq!(client.editors.order, [0, 2, 3]);
                assert_eq!(client.editors.tabs.len(), 2);
                assert_eq!(client.editors.budget.used(), 8);
            })
            .unwrap();
        for file in ["a.txt", "b.txt", "c.txt"] {
            std::fs::remove_file(repo.root.join(file)).unwrap();
        }
        std::fs::remove_dir(repo.root).unwrap();
    }

    #[gpui::test]
    fn save_all_coalesces_pending_revisions_and_respects_modal_state(cx: &mut TestAppContext) {
        let directory = std::env::temp_dir().join(format!(
            "rustgit-save-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let repository = rustgit_client::git::Repository {
            root: directory.clone(),
        };
        for path in ["first.txt", "second.txt"] {
            std::fs::write(directory.join(path), "original").unwrap();
        }
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, cx| {
                client.busy = true;
                for path in ["first.txt", "second.txt"] {
                    client.receive_editor_file(repository.editor_file(path.as_ref()).unwrap(), cx);
                }
                for tab in &client.editors.tabs {
                    tab.editor.update(cx, |editor, cx| {
                        editor.set_text("changed".into(), false, cx)
                    });
                }
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |client, _, cx| {
                assert!(client.editors.tabs.iter().all(|tab| tab.dirty));
                client.save_all_editors(false, cx);
                client.save_all_editors(false, cx);
                assert_eq!(client.editors.save_queue, [1, 2]);

                client.editors.save_queue.clear();
                client.editors.saving = Some(1);
                client.editors.saving_revision = client.editors.tabs[0].editor.read(cx).revision();
                client.save_all_editors(false, cx);
                assert_eq!(client.editors.save_queue, [2]);
                client.editors.tabs[0].editor.update(cx, |editor, cx| {
                    editor.set_text("newer revision".into(), false, cx)
                });
                client.save_all_editors(false, cx);
                client.save_all_editors(false, cx);
                assert_eq!(client.editors.save_queue, [2, 1]);

                client.editors.save_queue.clear();
                client.editors.saving = None;
                client.popup = Some(Popup::Settings);
                client.save_all_editors(true, cx);
                assert!(client.editors.save_queue.is_empty());
                client.popup = None;
                client.save_all_editors(true, cx);
                assert_eq!(client.editors.save_queue, [1, 2]);
            })
            .unwrap();
        for path in ["first.txt", "second.txt"] {
            std::fs::remove_file(directory.join(path)).unwrap();
        }
        std::fs::remove_dir(directory).unwrap();
    }
}
