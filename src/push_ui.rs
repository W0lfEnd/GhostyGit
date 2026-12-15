use crate::scrollbar::ListScrollbar;
use crate::{
    force_ui::{ForceConfirm, ForceMenu},
    input::{Editor, Submitted},
    modal::Ownership,
    remote_ui::DefineRemote,
    ui::{Client, button, checkbox, colored_icon, file_count, file_icon, icon, tool},
    worker::{Event, Kind, Request, Response},
};
use gpui::{prelude::*, *};
use rustgit_client::{
    git::{Change, Commit, LOG_PAGE_SIZE},
    history::Cache,
    push::{Options, Plan, Tags, Target, clean_branch_name, valid_ref_name},
    settings::PushPreferences,
    tree::{Row, rows},
};
use std::{collections::HashSet, path::PathBuf};

const PANEL: u32 = 0x191a1c;
const BORDER: u32 = 0x2b2d31;
const TEXT: u32 = 0xbcbec4;
const MUTED: u32 = 0x6f737a;
const BLUE: u32 = 0x71a1fe;
const SELECTED: u32 = 0x2a4371;

actions!(push_dialog, [Close, Next, Previous, Submit, EditTarget]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some("PushDialog")),
        KeyBinding::new("down", Next, Some("PushTree")),
        KeyBinding::new("up", Previous, Some("PushTree")),
        KeyBinding::new("ctrl-enter", Submit, Some("PushDialog")),
        KeyBinding::new("enter", Submit, Some("PushDialog")),
        KeyBinding::new("f2", EditTarget, Some("PushTree")),
    ]);
}

pub struct PushDialog {
    owner: WeakEntity<Client>,
    ownership: Option<Ownership>,
    title: SharedString,
    plan: Option<Plan>,
    history: Cache,
    selected: usize,
    commit: Option<Commit>,
    changes: Vec<Change>,
    files: Vec<PathBuf>,
    tree: Vec<Row>,
    collapsed: HashSet<PathBuf>,
    root_expanded: bool,
    tree_expanded: bool,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    files_scroll: UniformListScrollHandle,
    remote_scroll: UniformListScrollHandle,
    loading: bool,
    loading_page: bool,
    error: Option<String>,
    push_tags: bool,
    tag_mode: Tags,
    tag_menu: bool,
    push_menu: Option<WindowHandle<ForceMenu>>,
    force_window: Option<WindowHandle<ForceConfirm>>,
    preferences: PushPreferences,
    run_hooks: bool,
    show_details: bool,
    split: f32,
    dragging: bool,
    target_editor: Entity<Editor>,
    editing_target: bool,
    target_pending: Option<Target>,
    original_target: Option<Target>,
    initialized_target: bool,
    upstream_checked: bool,
    set_upstream: bool,
    manual_branch: bool,
    target_error: Option<String>,
    remote_menu: Option<Point<Pixels>>,
    remote_choice: usize,
    define_window: Option<WindowHandle<DefineRemote>>,
    adding_remote: bool,
}

impl PushDialog {
    pub fn new(
        owner: WeakEntity<Client>,
        title: SharedString,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let target_editor = cx.new(|cx| Editor::new("", false, cx));
        cx.observe(&target_editor, |this, editor, cx| {
            if this.editing_target {
                editor.update(cx, |editor, cx| {
                    editor.transform_text(clean_branch_name, cx)
                });
                this.target_error = None;
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &target_editor,
            window,
            |this, _, _: &Submitted, window, cx| this.finish_target(window, cx),
        )
        .detach();
        let editor_focus = target_editor.read(cx).focus.clone();
        cx.on_focus_out(&editor_focus, window, |_, _, window, cx| {
            cx.defer_in(window, |this, window, cx| {
                if this.editing_target && !this.target_editor.read(cx).focus.is_focused(window) {
                    this.finish_target(window, cx);
                }
            });
        })
        .detach();
        window.focus(&focus);
        cx.on_focus_in(&focus, window, |_, _, cx| cx.notify())
            .detach();
        cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify())
            .detach();
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| client.push_closed(cx));
            });
        })
        .detach();
        Self {
            owner,
            ownership: Some(Ownership::attach(window, parent)),
            title,
            plan: None,
            history: Cache::default(),
            selected: 0,
            commit: None,
            changes: Vec::new(),
            files: Vec::new(),
            tree: Vec::new(),
            collapsed: HashSet::new(),
            root_expanded: true,
            tree_expanded: true,
            focus,
            scroll: UniformListScrollHandle::new(),
            files_scroll: UniformListScrollHandle::new(),
            remote_scroll: UniformListScrollHandle::new(),
            loading: true,
            loading_page: false,
            error: None,
            push_tags: false,
            tag_mode: Tags::All,
            tag_menu: false,
            push_menu: None,
            force_window: None,
            preferences: PushPreferences::default(),
            run_hooks: true,
            show_details: true,
            split: 0.5,
            dragging: false,
            target_editor,
            editing_target: false,
            target_pending: None,
            original_target: None,
            initialized_target: false,
            upstream_checked: false,
            set_upstream: false,
            manual_branch: false,
            target_error: None,
            remote_menu: None,
            remote_choice: 0,
            define_window: None,
            adding_remote: false,
        }
    }

    fn request(&self, request: Request, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |client, cx| client.queue_push(request, cx));
        });
    }

    pub fn queue_failed(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.define_window {
            let _ = dialog.update(cx, |dialog, window, cx| {
                dialog.receive(
                    Err(rustgit_client::git::GitError(
                        "Git is busy. Try again.".into(),
                    )),
                    window,
                    cx,
                )
            });
            return;
        }
        self.adding_remote = false;
        self.loading = false;
        self.loading_page = false;
        self.error = Some("Git is busy. Try again.".into());
        cx.notify();
    }

    pub fn accept(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if event.kind == Kind::Remote {
            match event.result {
                Ok(Response::RemoteAdded(warning)) => {
                    self.adding_remote = false;
                    self.manual_branch = false;
                    self.set_upstream = false;
                    self.reload_target(None, false, cx);
                    if let Some(error) = warning {
                        let owner = self.owner.clone();
                        cx.defer(move |cx| {
                            let _ = owner.update(cx, |client, cx| {
                                client.report_push_error(format!("Fetch failed: {error}"), cx)
                            });
                        });
                    }
                }
                Ok(Response::RemoteCancelled) => {}
                result => {
                    if let Some(dialog) = self.define_window {
                        let _ = dialog
                            .update(cx, |dialog, window, cx| dialog.receive(result, window, cx));
                    } else if let Err(error) = result {
                        self.adding_remote = false;
                        self.error = Some(format!("Could not add remote: {error}"));
                    }
                }
            }
            cx.notify();
            return;
        }
        match event.result {
            Err(error) => {
                self.loading = false;
                self.loading_page = false;
                self.error = Some(error.to_string());
            }
            Ok(Response::PushPlan(plan, page, more, preferences)) => {
                self.preferences = preferences;
                if !self.initialized_target {
                    self.original_target = plan.target.clone().filter(|_| plan.can_set_upstream);
                    self.initialized_target = true;
                }
                self.target_pending = None;
                self.plan = Some(plan);
                self.loading = false;
                self.error = None;
                self.selected = 0;
                self.commit = None;
                self.history.clear();
                self.history.loaded = page.commits.len();
                self.history.has_more = more;
                self.history.insert(page);
                self.request(Request::PushFiles(None), cx);
            }
            Ok(Response::PushHistory(pages, loaded, more)) => {
                self.loading_page = false;
                self.history.loaded = loaded;
                self.history.has_more = more;
                for page in pages {
                    self.history.insert(page);
                }
            }
            Ok(Response::PushFiles(changes)) => {
                self.changes = changes;
                self.files = self
                    .changes
                    .iter()
                    .map(|change| change.path.clone())
                    .collect();
                self.tree = rows(&self.files, &self.collapsed);
            }
            _ => {}
        }
        let _ = window;
        if std::env::var_os("RUSTGIT_PUSH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!(
                "PUSH kind={:?} loaded={} selected={} files={:?} error={:?} target={:?} source={:?}",
                event.kind,
                self.history.loaded,
                self.selected,
                self.files
                    .iter()
                    .map(|path| path.to_string_lossy())
                    .collect::<Vec<_>>(),
                self.error,
                self.display_target(),
                self.plan.as_ref().map(Plan::source_label)
            );
        }
        cx.notify();
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_target {
            self.finish_target(window, cx);
            return;
        }
        if self.adding_remote {
            return;
        }
        let commit = if index == 0 {
            None
        } else {
            self.history.get(index - 1).map(|(c, _)| c.clone())
        };
        if index != 0 && commit.is_none() {
            return;
        }
        self.selected = index;
        self.commit = commit;
        self.changes.clear();
        self.files.clear();
        self.tree.clear();
        window.focus(&self.focus);
        self.scroll.scroll_to_item(index, ScrollStrategy::Center);
        self.request(
            Request::PushFiles(self.commit.as_ref().map(|c| c.id.clone())),
            cx,
        );
        cx.notify();
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote_menu.is_some() {
            self.choose_remote(self.remote_choice, window, cx);
            return;
        }
        if self.editing_target {
            self.finish_target(window, cx);
            return;
        }
        self.execute_push(false, false, window, cx);
    }

    fn execute_push(
        &mut self,
        force: bool,
        remember_force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading || self.error.is_some() || self.adding_remote {
            return;
        }
        let Some(plan) = self
            .plan
            .as_ref()
            .filter(|p| p.target.is_some() && p.source_id.is_some())
        else {
            return;
        };
        self.request(
            Request::Push {
                plan: Box::new(plan.clone()),
                options: Options {
                    tags: if self.push_tags {
                        self.tag_mode
                    } else {
                        Tags::None
                    },
                    skip_hooks: !self.run_hooks,
                    set_upstream: self.set_upstream,
                    force,
                },
                remember_force,
            },
            cx,
        );
        window.remove_window();
    }

    fn force_allowed(&self) -> bool {
        !self.loading
            && !self.editing_target
            && !self.adding_remote
            && self.error.is_none()
            && self.plan.as_ref().is_some_and(|p| {
                p.source_id.is_some()
                    && p.target
                        .as_ref()
                        .is_some_and(PushPreferences::force_allowed)
            })
    }

    pub(crate) fn force_menu_closed(
        &mut self,
        chosen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.push_menu = None;
        if chosen {
            self.request_force(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn force_closed(
        &mut self,
        approved: bool,
        remember: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.force_window = None;
        if approved && self.force_allowed() {
            self.execute_push(true, remember, window, cx);
        }
        cx.notify();
    }

    fn request_force(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.force_allowed() {
            return;
        }
        let target = self.plan.as_ref().unwrap().target.as_ref().unwrap();
        if self.preferences.silent(target) {
            self.execute_push(true, false, window, cx);
            return;
        }
        let branch = target.branch.clone();
        let height = ForceConfirm::height(&branch, window);
        let bounds = Bounds::new(
            window.bounds().center() - point(px(220.), height / 2.),
            size(px(440.), height),
        );
        let owner = window
            .window_handle()
            .downcast::<Self>()
            .expect("Push window");
        let parent = crate::modal::native_handle(window);
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Force Push".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| ForceConfirm::new(owner, branch, parent, window, cx)),
        ) {
            Ok(dialog) => self.force_window = Some(dialog),
            Err(error) => self.error = Some(format!("Cannot open Force Push: {error}")),
        }
        cx.notify();
    }

    fn open_push_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.push_menu {
            let _ = menu.update(cx, |_, window, _| window.remove_window());
            return;
        }
        let bounds = window.bounds();
        let popup = Bounds::new(
            bounds.origin + point(bounds.size.width - px(202.), bounds.size.height - px(2.)),
            size(px(111.), px(40.)),
        );
        let owner = window
            .window_handle()
            .downcast::<Self>()
            .expect("Push window");
        let allowed = self.force_allowed();
        let parent = crate::modal::native_handle(window);
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(popup)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Push options".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                kind: WindowKind::PopUp,
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| ForceMenu::new(owner, allowed, parent, window, cx)),
        ) {
            Ok(menu) => self.push_menu = Some(menu),
            Err(error) => self.error = Some(format!("Cannot open Push options: {error}")),
        }
        cx.notify();
    }

    fn display_target(&self) -> Option<&Target> {
        self.target_pending
            .as_ref()
            .or_else(|| self.plan.as_ref().and_then(|plan| plan.target.as_ref()))
    }

    fn reload_target(
        &mut self,
        target: Option<Target>,
        changed_remote: bool,
        cx: &mut Context<Self>,
    ) {
        self.target_pending = target.clone();
        self.loading = true;
        self.loading_page = false;
        self.error = None;
        self.history.clear();
        self.selected = 0;
        self.commit = None;
        self.changes.clear();
        self.files.clear();
        self.tree.clear();
        let request = if let Some(source) = self.plan.as_ref().and_then(Plan::revision_source) {
            Request::PushRetargetRevision {
                source: source.clone(),
                target,
                choose_remote_mapping: changed_remote && !self.manual_branch,
            }
        } else {
            let source = self
                .plan
                .as_ref()
                .and_then(Plan::selected_branch)
                .map(str::to_owned);
            match (source, changed_remote) {
                (Some(source), true) => {
                    Request::PushChooseRemoteFromBranch(source, target.unwrap(), self.manual_branch)
                }
                (Some(source), false) => Request::PushOpenBranch(source, target),
                (None, true) => Request::PushChooseRemote(target.unwrap(), self.manual_branch),
                (None, false) => Request::PushOpen(target),
            }
        };
        self.request(request, cx);
        cx.notify();
    }

    fn edit_target(&mut self, _: &EditTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.adding_remote || self.selected != 0 {
            return;
        }
        let Some(target) = self.display_target().cloned() else {
            return;
        };
        self.target_error = None;
        self.editing_target = true;
        self.remote_menu = None;
        self.target_editor
            .update(cx, |editor, cx| editor.set_text(target.branch, true, cx));
        window.focus(&self.target_editor.read(cx).focus);
        cx.notify();
    }

    fn upstream_visible(&self, cx: &App) -> bool {
        self.original_target.as_ref().is_some_and(|original| {
            let branch_text = self.target_editor.read(cx).snapshot();
            let branch = branch_text.as_str();
            valid_ref_name(branch)
                && (branch != original.branch
                    || self
                        .display_target()
                        .is_some_and(|target| target.remote != original.remote))
        })
    }

    fn finish_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_target {
            return;
        }
        let branch = self.target_editor.read(cx).text_owned();
        if !valid_ref_name(&branch) {
            self.target_error = Some(format!("Invalid destination branch name: {branch}"));
            window.focus(&self.target_editor.read(cx).focus);
            cx.notify();
            return;
        }
        let Some(mut target) = self.display_target().cloned() else {
            return;
        };
        self.set_upstream = self.upstream_visible(cx) && self.upstream_checked;
        self.editing_target = false;
        self.target_error = None;
        window.focus(&self.focus);
        if target.branch != branch {
            target.branch = branch;
            self.manual_branch = true;
            self.reload_target(Some(target), false, cx);
        }
        cx.notify();
    }

    fn close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.push_menu.take() {
            let _ = menu.update(cx, |_, window, _| window.remove_window());
        } else if self.remote_menu.take().is_some() || self.tag_menu {
            self.tag_menu = false;
        } else if self.editing_target {
            self.editing_target = false;
            self.target_error = None;
            window.focus(&self.focus);
        } else {
            window.remove_window();
        }
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote_menu.is_some() {
            let count = self.plan.as_ref().map_or(0, |plan| plan.remotes.len());
            self.remote_choice = self.remote_choice.saturating_add_signed(delta).min(count);
            cx.notify();
        } else {
            self.select(
                self.selected
                    .saturating_add_signed(delta)
                    .min(self.history.loaded),
                window,
                cx,
            );
        }
    }

    fn show_remotes(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading || self.adding_remote {
            return;
        }
        if self
            .plan
            .as_ref()
            .is_none_or(|plan| plan.remotes.is_empty())
        {
            self.show_define(window, cx);
            return;
        }
        self.remote_choice = self
            .plan
            .as_ref()
            .and_then(|plan| {
                plan.remotes.iter().position(|remote| {
                    self.display_target()
                        .is_some_and(|target| &target.remote == remote)
                })
            })
            .unwrap_or(0);
        self.remote_menu = Some(position);
        self.tag_menu = false;
        if let Some(menu) = self.push_menu.take() {
            let _ = menu.update(cx, |_, window, _| window.remove_window());
        }
        window.focus(&self.focus);
        cx.notify();
    }

    fn choose_remote(&mut self, choice: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_menu = None;
        let remote = self
            .plan
            .as_ref()
            .and_then(|plan| plan.remotes.get(choice))
            .cloned();
        if let Some(remote) = remote {
            if let Some(mut target) = self.display_target().cloned()
                && target.remote != remote
            {
                target.remote = remote;
                self.reload_target(Some(target), true, cx);
            }
        } else {
            self.show_define(window, cx);
        }
        cx.notify();
    }

    fn show_define(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.adding_remote {
            return;
        }
        if let Some(dialog) = self.define_window
            && dialog
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let bounds = Bounds::new(
            window.bounds().center() - point(px(203.5), px(103.5)),
            size(px(407.), px(207.)),
        );
        let owner = cx.weak_entity();
        let parent = crate::modal::native_handle(window);
        let remotes = self
            .plan
            .as_ref()
            .map_or_else(Vec::new, |plan| plan.remotes.clone());
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Define Remote".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| DefineRemote::new(owner, remotes, parent, window, cx)),
        ) {
            Ok(dialog) => self.define_window = Some(dialog),
            Err(error) => self.error = Some(format!("Cannot open Define Remote: {error}")),
        }
        cx.notify();
    }

    pub(crate) fn queue_remote(&self, request: Request, cx: &mut Context<Self>) {
        self.request(request, cx);
    }
    pub(crate) fn add_remote(
        &mut self,
        name: String,
        url: String,
        fetch: bool,
        cx: &mut Context<Self>,
    ) {
        self.adding_remote = true;
        self.request(Request::AddRemote { name, url, fetch }, cx);
        cx.notify();
    }
    pub(crate) fn define_closed(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        self.define_window = None;
        if !confirmed {
            self.request(Request::CancelRemote, cx);
        }
        cx.notify();
    }

    fn target_input(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("push-target-input")
            .h(px(20.))
            .w_full()
            .pl(px(12.))
            .flex()
            .items_center()
            .border_y_1()
            .border_color(rgb(if self.target_error.is_some() {
                0xe64c65
            } else {
                BORDER
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(20.))
                    .child(self.target_editor.clone()),
            )
            .when(self.upstream_visible(cx), |d| {
                d.child(
                    div()
                        .id("set-upstream")
                        .pl(px(5.))
                        .pr(px(10.))
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(checkbox(self.upstream_checked))
                        .child("Set upstream")
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.upstream_checked = !this.upstream_checked;
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    fn remotes_popup(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(position) = self.remote_menu else {
            return div().into_any_element();
        };
        let count = self.plan.as_ref().map_or(0, |plan| plan.remotes.len());
        div()
            .id("push-remotes")
            .absolute()
            .left(position.x)
            .top(position.y)
            .w(px(122.))
            .p(px(8.))
            .bg(rgb(0x2b2d30))
            .border_1()
            .border_color(rgb(0x4e5157))
            .rounded(px(5.))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.remote_menu = None;
                cx.notify();
            }))
            .child(
                uniform_list(
                    "remote-choices",
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|index| {
                                div()
                                    .id(("remote-choice", index))
                                    .w_full()
                                    .h(px(24.))
                                    .px(px(8.))
                                    .rounded(px(4.))
                                    .flex()
                                    .items_center()
                                    .when(this.remote_choice == index, |d| d.bg(rgb(SELECTED)))
                                    .child(this.plan.as_ref().unwrap().remotes[index].clone())
                                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                        if this.remote_choice != index {
                                            this.remote_choice = index;
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.choose_remote(index, window, cx)
                                    }))
                                    .into_any_element()
                            })
                            .collect()
                    }),
                )
                .with_scrollbar(&self.remote_scroll)
                .w_full()
                .h(px((count as f32 * 24.).min(360.))),
            )
            .child(div().mt(px(4.)).mb(px(4.)).h(px(1.)).bg(rgb(0x4e5157)))
            .child(
                div()
                    .id("define-remote-choice")
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .when(self.remote_choice == count, |d| d.bg(rgb(SELECTED)))
                    .child("Define remote")
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.remote_choice != count {
                            this.remote_choice = count;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.remote_menu = None;
                        this.show_define(window, cx);
                    })),
            )
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = 1 + if self.tree_expanded {
            self.history.loaded + usize::from(self.history.has_more)
        } else {
            0
        };
        uniform_list(
            "outgoing",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                let start = range.start.saturating_sub(1);
                let end = range.end.saturating_sub(1).min(this.history.loaded);
                this.history.touch_range(start..end);
                if !this.loading && !this.loading_page && this.error.is_none() && end > start {
                    let offsets: Vec<_> = (start / LOG_PAGE_SIZE..=(end - 1) / LOG_PAGE_SIZE)
                        .map(|n| n * LOG_PAGE_SIZE)
                        .filter(|offset| !this.history.contains_page(*offset))
                        .take(3)
                        .collect();
                    if !offsets.is_empty() {
                        this.loading_page = true;
                        this.request(Request::PushPages(offsets), cx);
                    }
                }
                if !this.loading_page
                    && range.end > this.history.loaded + 1
                    && this.history.has_more
                {
                    this.loading_page = true;
                    this.request(Request::PushPages(vec![this.history.loaded]), cx);
                }
                range
                    .map(|index| {
                        if index == 0 && this.editing_target {
                            return this.target_input(cx);
                        }
                        let active = this.selected == index;
                        let row = div()
                            .id(("outgoing-row", index))
                            .h(px(20.))
                            .w_full()
                            .flex()
                            .items_center()
                            .pr(px(6.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(active, |d| {
                                d.bg(rgb(if this.focus.is_focused(window) {
                                    SELECTED
                                } else {
                                    0x343638
                                }))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select(index, window, cx)
                            }));
                        if index == 0 {
                            let source: SharedString = this
                                .plan
                                .as_ref()
                                .map_or("HEAD", Plan::source_label)
                                .to_owned()
                                .into();
                            row.pl(px(15.))
                                .gap(px(4.))
                                .child(source)
                                .child("→")
                                .when_some(this.display_target(), |d, target| {
                                    d.child(
                                        div()
                                            .id("choose-push-remote")
                                            .text_color(rgb(BLUE))
                                            .underline()
                                            .child(target.remote.clone())
                                            .on_click(cx.listener(
                                                |this, event: &ClickEvent, window, cx| {
                                                    cx.stop_propagation();
                                                    this.show_remotes(event.position(), window, cx);
                                                },
                                            )),
                                    )
                                    .child(":")
                                    .child(
                                        div()
                                            .id("edit-push-target")
                                            .text_color(rgb(BLUE))
                                            .underline()
                                            .child(target.branch.clone())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.selected = 0;
                                                this.edit_target(&EditTarget, window, cx);
                                            })),
                                    )
                                    .when(
                                        !this.loading
                                            && (this.plan.as_ref().is_some_and(Plan::new_branch)
                                                || this.set_upstream),
                                        |d| {
                                            d.child(
                                                div()
                                                    .px(px(2.))
                                                    .rounded(px(4.))
                                                    .text_size(px(10.))
                                                    .line_height(px(16.))
                                                    .bg(if active {
                                                        rgba(0xced0d61e)
                                                    } else {
                                                        rgb(0x313b32)
                                                    })
                                                    .text_color(rgb(if active {
                                                        TEXT
                                                    } else {
                                                        0x6ba65d
                                                    }))
                                                    .child(
                                                        match (
                                                            this.plan
                                                                .as_ref()
                                                                .is_some_and(Plan::new_branch),
                                                            this.set_upstream,
                                                        ) {
                                                            (true, true) => "New & Upstream",
                                                            (true, false) => "New",
                                                            _ => "Upstream",
                                                        },
                                                    ),
                                            )
                                        },
                                    )
                                })
                                .when(this.display_target().is_none(), |d| {
                                    d.when(
                                        this.plan
                                            .as_ref()
                                            .is_some_and(|plan| plan.source_id.is_none()),
                                        |d| {
                                            d.child(
                                                div()
                                                    .text_color(rgb(0xf57e84))
                                                    .child("Empty repository"),
                                            )
                                        },
                                    )
                                    .when(
                                        this.plan
                                            .as_ref()
                                            .is_some_and(|plan| plan.source_id.is_some()),
                                        |d| {
                                            d.child(
                                                div()
                                                    .id("define-remote-link")
                                                    .text_color(rgb(BLUE))
                                                    .underline()
                                                    .child("Define remote")
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            cx.stop_propagation();
                                                            this.show_define(window, cx);
                                                        },
                                                    )),
                                            )
                                        },
                                    )
                                })
                                .into_any_element()
                        } else {
                            let label: SharedString = this
                                .history
                                .get(index - 1)
                                .map_or("Loading…", |(commit, _)| commit.subject.as_str())
                                .to_owned()
                                .into();
                            row.pl(px(30.)).child(label).into_any_element()
                        }
                    })
                    .collect()
            }),
        )
        .with_scrollbar(&self.scroll)
        .into_any_element()
    }

    fn file_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        uniform_list(
            "push-files",
            if self.root_expanded {
                self.tree.len() + 1
            } else {
                1
            },
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let base = div()
                            .id(("push-file", index))
                            .h(px(24.))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .pr(px(8.));
                        if index == 0 {
                            return base
                                .pl(px(12.))
                                .gap(px(6.))
                                .child(icon(if this.root_expanded { "down" } else { "right" }))
                                .child(icon("folder"))
                                .child(
                                    div()
                                        .text_color(rgb(MUTED))
                                        .child(file_count(this.files.len())),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.root_expanded = !this.root_expanded;
                                    cx.notify();
                                }))
                                .into_any_element();
                        }
                        let row = &this.tree[index - 1];
                        let path = row.path.clone();
                        let folder = row.folder;
                        let color = if folder {
                            TEXT
                        } else {
                            match this
                                .changes
                                .iter()
                                .find(|c| c.path == path)
                                .map(|c| c.index)
                            {
                                Some(b'A') => 0x73bd79,
                                Some(b'D') => 0x787b83,
                                _ => 0x54a8fb,
                            }
                        };
                        base.pl(px(30. + row.depth as f32 * 20.))
                            .when(folder, |d| {
                                d.child(icon(if this.collapsed.contains(&path) {
                                    "right"
                                } else {
                                    "down"
                                }))
                                .child(icon("folder"))
                            })
                            .when(!folder, |d| {
                                d.child(div().w(px(16.)).flex_shrink_0())
                                    .child(file_icon(&path))
                            })
                            .child(div().text_color(rgb(color)).child(row.label.clone()))
                            .when(folder, |d| {
                                d.child(
                                    div()
                                        .text_color(rgb(MUTED))
                                        .child(file_count(row.file_count)),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if folder {
                                    if !this.collapsed.remove(&path) {
                                        this.collapsed.insert(path.clone());
                                    }
                                    this.tree = rows(&this.files, &this.collapsed);
                                    cx.notify();
                                }
                            }))
                            .into_any_element()
                    })
                    .collect()
            }),
        )
        .pt(px(3.))
        .with_scrollbar(&self.files_scroll)
        .flex_1()
        .min_h_0()
        .into_any_element()
    }
}

impl Render for PushDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = !self.loading
            && !self.editing_target
            && !self.adding_remote
            && self.error.is_none()
            && self
                .plan
                .as_ref()
                .is_some_and(|p| p.target.is_some() && p.source_id.is_some());
        div()
            .id("push-dialog")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(20.))
            .key_context("PushDialog")
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::submit))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if this.dragging {
                    this.split = (f32::from(event.position.x)
                        / f32::from(window.viewport_size().width))
                    .clamp(0.2, 0.8);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .child(
                div()
                    .h(px(40.))
                    .flex_shrink_0()
                    .pl(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon("app-logo"))
                    .child(self.title.clone())
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("close-push")
                            .occlude()
                            .w(px(32.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|d| d.bg(rgb(0xc42b1c)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(icon("close"))
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .w(relative(self.split))
                            .min_w_0()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .pt(px(10.))
                            .track_focus(&self.focus)
                            .key_context("PushTree")
                            .on_action(cx.listener(Self::edit_target))
                            .on_action(cx.listener(|this, _: &Next, window, cx| {
                                this.move_selection(1, window, cx)
                            }))
                            .on_action(cx.listener(|this, _: &Previous, window, cx| {
                                this.move_selection(-1, window, cx)
                            }))
                            .child(self.list(cx))
                            .when_some(self.error.clone(), |d, error| {
                                d.child(div().p(px(12.)).text_color(rgb(0xf57e84)).child(error))
                            }),
                    )
                    .child(
                        div()
                            .id("push-splitter")
                            .w(px(1.))
                            .h_full()
                            .bg(rgb(BORDER))
                            .cursor(CursorStyle::ResizeLeftRight)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| this.dragging = true),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(px(36.))
                                    .px(px(6.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .border_b_1()
                                    .border_color(rgb(BORDER))
                                    .child(tool("diff", "Show Diff").opacity(0.45))
                                    .child(tool("eye", "View Options").opacity(0.45))
                                    .child(tool("push-edit", "Edit Source").opacity(0.35))
                                    .child(div().w(px(1.)).h(px(20.)).mx(px(4.)).bg(rgb(BORDER)))
                                    .child(
                                        tool("push-details", "Show Details")
                                            .bg(rgb(0x343638))
                                            .when(self.commit.is_none(), |d| d.opacity(0.45))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.commit.is_some() {
                                                    this.show_details = !this.show_details;
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(div().flex_1())
                                    .child(tool("push-expand", "Expand All").on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.root_expanded = true;
                                            this.collapsed.clear();
                                            this.tree = rows(&this.files, &this.collapsed);
                                            cx.notify();
                                        },
                                    )))
                                    .child(tool("push-collapse", "Collapse All").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.root_expanded = false;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .child(self.file_tree(cx))
                            .when(self.show_details && self.commit.is_some(), |d| {
                                let commit = self.commit.as_ref().unwrap();
                                d.child(
                                    div()
                                        .h(relative(0.33))
                                        .flex_shrink_0()
                                        .border_t_1()
                                        .border_color(rgb(BORDER))
                                        .px(px(14.))
                                        .pt(px(12.))
                                        .flex()
                                        .flex_col()
                                        .gap(px(20.))
                                        .child(
                                            div()
                                                .font_family("JetBrains Mono")
                                                .font_weight(FontWeight::BOLD)
                                                .child(commit.subject.clone()),
                                        )
                                        .child(
                                            StyledText::new(format!(
                                                "{} {} <{}> on {}",
                                                &commit.id[..8],
                                                commit.author,
                                                commit.email,
                                                commit.date
                                            ))
                                            .with_highlights([(
                                                10 + commit.author.len()
                                                    ..12 + commit.author.len() + commit.email.len(),
                                                HighlightStyle {
                                                    color: Some(rgb(BLUE).into()),
                                                    ..Default::default()
                                                },
                                            )]),
                                        ),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .h(px(53.))
                    .px(px(15.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(23.))
                            .h(px(23.))
                            .mr(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(0x393b40))
                            .child(icon("push-help")),
                    )
                    .child(
                        div()
                            .id("push-tags")
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(checkbox(self.push_tags))
                            .child("Push tags:")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.push_tags = !this.push_tags;
                                this.tag_menu = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(140.))
                            .child(
                                div()
                                    .id("push-tag-mode")
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .border_1()
                                    .border_color(rgb(0x40434a))
                                    .rounded(px(4.))
                                    .w_full()
                                    .px(px(12.))
                                    .justify_between()
                                    .children([
                                        div().child(if self.tag_mode == Tags::Follow {
                                            "Current Branch"
                                        } else {
                                            "All"
                                        }),
                                        colored_icon("down", TEXT),
                                    ])
                                    .when(!self.push_tags, |d| d.opacity(0.45))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.push_tags {
                                            this.tag_menu = !this.tag_menu;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .when(self.tag_menu, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .bottom(px(30.))
                                        .left_0()
                                        .w_full()
                                        .p(px(4.))
                                        .bg(rgb(0x2b2d30))
                                        .border_1()
                                        .border_color(rgb(0x4e5157))
                                        .rounded(px(4.))
                                        .children(
                                            [(Tags::All, "All"), (Tags::Follow, "Current Branch")]
                                                .into_iter()
                                                .map(|(mode, label)| {
                                                    div()
                                                        .id(label)
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .hover(|d| d.bg(rgb(SELECTED)))
                                                        .child(label)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.tag_mode = mode;
                                                                this.tag_menu = false;
                                                                cx.notify();
                                                            },
                                                        ))
                                                }),
                                        ),
                                )
                            }),
                    )
                    .when(self.plan.as_ref().is_some_and(|p| p.has_hook), |d| {
                        d.child(
                            div()
                                .id("run-hooks")
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(checkbox(self.run_hooks))
                                .child("Run Git hooks")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_hooks = !this.run_hooks;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("push-submit")
                            .relative()
                            .w(px(103.))
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .text_color(rgb(if enabled { 0xffffff } else { 0x5a5d63 }))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(rgb(if enabled { 0x3574f0 } else { 0x393b40 }))
                            .bg(rgb(if enabled { 0x3574f0 } else { PANEL }))
                            .child(
                                div()
                                    .id("push-normal")
                                    .h_full()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child("Push")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit(&Submit, window, cx)
                                    })),
                            )
                            .child(div().w(px(1.)).h(px(20.)).bg(rgb(if enabled {
                                0x5f8ee6
                            } else {
                                0x393b40
                            })))
                            .child(
                                div()
                                    .id("push-options")
                                    .w(px(27.))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(colored_icon(
                                        "down",
                                        if enabled { TEXT } else { 0x5a5d63 },
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_push_menu(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        button("Cancel")
                            .w(px(72.))
                            .px_0()
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(self.remotes_popup(cx))
    }
}
