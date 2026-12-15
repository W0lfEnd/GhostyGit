use super::*;
use crate::scrollbar::ListScrollbar;
use rustgit_client::commit_actions::{
    HistoryEdit, HistoryEditPlan, HistoryEditResult, Operation as GitOperation, Prepared, ResetMode,
};
use rustgit_client::history::Relative;

const RELATED_WIDTH: f32 = 580.;
const RELATED_ROW: f32 = 24.;
const RELATED_VISIBLE: usize = 10;

#[path = "commit_message_ui.rs"]
mod commit_message_ui;

actions!(
    commit_context,
    [
        Open,
        Copy,
        GoParent,
        GoChild,
        NewBranch,
        EditMessage,
        Next,
        Previous,
        First,
        Last,
        Accept,
        Cancel,
        FocusNext,
        FocusPrevious
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("shift-f10", Open, Some("CommitLog")),
        KeyBinding::new("menu", Open, Some("CommitLog")),
        KeyBinding::new("right", GoParent, Some("CommitLog")),
        KeyBinding::new("ctrl-alt-n", NewBranch, Some("CommitLog || CommitContext")),
        KeyBinding::new("f2", EditMessage, Some("CommitLog || CommitContext")),
        KeyBinding::new("left", GoChild, Some("CommitLog")),
        KeyBinding::new("ctrl-alt-shift-c", Copy, Some("CommitLog")),
        KeyBinding::new("down", Next, Some("CommitContext || CommitAdjacent")),
        KeyBinding::new("up", Previous, Some("CommitContext || CommitAdjacent")),
        KeyBinding::new("home", First, Some("CommitContext || CommitAdjacent")),
        KeyBinding::new("end", Last, Some("CommitContext || CommitAdjacent")),
        KeyBinding::new("enter", Accept, Some("CommitContext || CommitAdjacent")),
        KeyBinding::new("space", Accept, Some("CommitContext")),
        KeyBinding::new("escape", Cancel, Some("CommitContext || CommitAdjacent")),
        KeyBinding::new("escape", Cancel, Some("CommitConfirmation")),
        KeyBinding::new("enter", Accept, Some("CommitConfirmation")),
        KeyBinding::new("down", Next, Some("CommitConfirmation")),
        KeyBinding::new("up", Previous, Some("CommitConfirmation")),
        KeyBinding::new("tab", FocusNext, Some("CommitConfirmation")),
        KeyBinding::new("shift-tab", FocusPrevious, Some("CommitConfirmation")),
    ]);
    commit_message_ui::bind_keys(cx);
}

pub(super) struct State {
    menu: Option<Menu>,
    pub(super) confirmation: Option<Prepared>,
    pub(super) log_focus: FocusHandle,
    focus: FocusHandle,
    focus_confirmation: bool,
    reset_control: usize,
    navigation: Option<Navigation>,
    adjacent: Option<Adjacent>,
    focus_adjacent: bool,
    restore_log_focus: bool,
    focus_rewritten_commit: bool,
    pub(super) pending_message: Option<Box<HistoryEditPlan>>,
    message_window: Option<WindowHandle<commit_message_ui::Dialog>>,
    rewritten_commit: Option<String>,
}
impl State {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            menu: None,
            confirmation: None,
            focus_confirmation: false,
            reset_control: 0,
            navigation: None,
            adjacent: None,
            focus_adjacent: false,
            restore_log_focus: false,
            focus_rewritten_commit: false,
            pending_message: None,
            message_window: None,
            rewritten_commit: None,
            log_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
        }
    }
    pub(super) fn dismiss(&mut self) {
        self.menu = None;
        self.cancel_navigation();
    }

    pub(super) fn cancel_navigation(&mut self) -> bool {
        let reading = self.navigation.take().is_some();
        self.restore_log_focus |= self.adjacent.take().is_some();
        self.focus_adjacent = false;
        reading
    }
}

struct Navigation {
    source: String,
    parent: bool,
    anchor: Point<Pixels>,
    target: Option<Relative>,
}

struct Adjacent {
    navigation: Navigation,
    rows: Vec<Relative>,
    selected: usize,
    scroll: UniformListScrollHandle,
}
struct Menu {
    commit: Arc<Commit>,
    position: Point<Pixels>,
    cursor: usize,
    pointer: Option<Point<Pixels>>,
    history_edit: (bool, bool),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Operation {
    Copy,
    Patch,
    Checkout,
    Browse,
    Compare,
    CherryPick,
    Reset,
    Revert,
    Undo,
    Reword,
    PushUpTo,
    Branch,
    Tag,
    Parent,
    Child,
}
struct Item {
    label: &'static str,
    shortcut: &'static str,
    operation: Operation,
    enabled: bool,
    separator: bool,
}

impl Client {
    fn commit_operations(&self, commit: &Commit) -> Vec<Item> {
        let active = self.repo.is_some() && !self.busy;
        let clean = active && !self.snapshot.merging && self.snapshot.changes.is_empty();
        let (undo, reword) = self
            .commit_context
            .menu
            .as_ref()
            .filter(|menu| menu.commit.id == commit.id)
            .map_or((false, false), |menu| menu.history_edit);
        let can_edit = active && !self.snapshot.merging;
        [
            (
                "Copy Revision Number",
                "Ctrl+Alt+Shift+C",
                Operation::Copy,
                active,
                false,
            ),
            (
                "Create Patch…",
                "",
                Operation::Patch,
                active && commit.parents.len() <= 1,
                false,
            ),
            (
                "Cherry-Pick",
                "",
                Operation::CherryPick,
                clean && commit.parents.len() <= 1,
                false,
            ),
            (
                "Checkout Revision",
                "",
                Operation::Checkout,
                active && !self.snapshot.merging,
                true,
            ),
            (
                "Show Repository at Revision",
                "",
                Operation::Browse,
                active,
                false,
            ),
            ("Compare with Local", "", Operation::Compare, active, false),
            (
                "Reset Current Branch to Here…",
                "",
                Operation::Reset,
                active && !self.snapshot.merging,
                true,
            ),
            (
                "Revert Commit",
                "",
                Operation::Revert,
                clean && commit.parents.len() <= 1,
                false,
            ),
            (
                "Undo Commit…",
                "",
                Operation::Undo,
                can_edit && undo && commit.parents.len() == 1,
                false,
            ),
            (
                "Edit Commit Message…",
                "F2",
                Operation::Reword,
                can_edit && reword && (undo || commit.parents.len() <= 1),
                true,
            ),
            (
                "Push All up to Here…",
                "",
                Operation::PushUpTo,
                active,
                false,
            ),
            ("New Branch…", "Ctrl+Alt+N", Operation::Branch, active, true),
            ("New Tag…", "", Operation::Tag, active, false),
            (
                "Go to Child Commit",
                "Left",
                Operation::Child,
                active && self.has_adjacent(commit, false),
                true,
            ),
            (
                "Go to Parent Commit",
                "Right",
                Operation::Parent,
                active && self.has_adjacent(commit, true),
                false,
            ),
        ]
        .into_iter()
        .map(|(label, shortcut, operation, enabled, separator)| Item {
            label,
            shortcut,
            operation,
            enabled,
            separator,
        })
        .collect()
    }
    fn has_adjacent(&self, commit: &Commit, parent: bool) -> bool {
        self.selected_commit
            .and_then(|index| self.history.get(index))
            .is_some_and(|(selected, graph)| {
                selected.id == commit.id
                    && if parent {
                        !graph.outgoing.is_empty()
                    } else {
                        !graph.arriving.is_empty()
                    }
            })
    }
    pub(super) fn open_commit_context(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.repo.is_none() {
            return;
        }
        let Some((commit, _)) = self.history.get(index) else {
            return;
        };
        let commit = commit.clone();
        if self.selected_commit != Some(index) {
            self.select_commit(index, cx);
        }
        self.popup = None;
        self.saved_menu = None;
        self.changes_menu = None;
        self.log_filters.menu = None;
        self.cancel_log_navigation();
        self.commit_context.restore_log_focus = false;
        let items = self.commit_operations(&commit);
        let height = 12.
            + items.len() as f32 * 24.
            + items.iter().filter(|item| item.separator).count() as f32 * 9.;
        self.commit_context.menu = Some(Menu {
            commit: Arc::new(commit),
            position: point(
                px(f32::from(position.x)
                    .clamp(0., (f32::from(window.viewport_size().width) - 337.).max(0.))),
                px(f32::from(position.y).clamp(
                    0.,
                    (f32::from(window.viewport_size().height) - height).max(0.),
                )),
            ),
            cursor: items.iter().position(|item| item.enabled).unwrap_or(0),
            pointer: None,
            history_edit: (false, false),
        });
        window.focus(&self.commit_context.focus);
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "COMMIT_MENU opened index={} id={} x={} y={}",
                index,
                self.commit_context.menu.as_ref().unwrap().commit.id,
                f32::from(self.commit_context.menu.as_ref().unwrap().position.x),
                f32::from(self.commit_context.menu.as_ref().unwrap().position.y)
            );
        }
        if !self.snapshot.merging {
            let id = self.commit_context.menu.as_ref().unwrap().commit.id.clone();
            self.request(Request::HistoryEditAvailability(id), cx);
        }
        cx.notify();
    }
    pub(super) fn commit_message_key(
        &mut self,
        _: &EditMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(commit) = self.selection.clone() {
            self.close_commit_context(window, cx);
            self.run_commit_operation(Operation::Reword, commit, window, cx);
        }
    }
    pub(super) fn commit_new_branch_key(
        &mut self,
        _: &NewBranch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let commit = self
            .commit_context
            .menu
            .as_ref()
            .map(|menu| menu.commit.as_ref().clone())
            .or_else(|| self.selection.clone());
        if let Some(commit) = commit {
            self.close_commit_context(window, cx);
            self.run_commit_operation(Operation::Branch, commit, window, cx);
        }
    }
    pub(super) fn commit_parent_key(
        &mut self,
        _: &GoParent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(commit) = self.selection.clone() {
            self.run_commit_operation(Operation::Parent, commit, window, cx);
        }
    }
    pub(super) fn commit_child_key(
        &mut self,
        _: &GoChild,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(commit) = self.selection.clone() {
            self.run_commit_operation(Operation::Child, commit, window, cx);
        }
    }
    pub(super) fn copy_commit_key(
        &mut self,
        _: &Copy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(commit) = self.selection.clone() {
            self.run_commit_operation(Operation::Copy, commit, window, cx);
        }
    }
    pub(super) fn commit_context_key(
        &mut self,
        _: &Open,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.selected_commit {
            let offset = f32::from(self.log_scroll.0.borrow().base_handle.offset().y);
            self.open_commit_context(
                index,
                point(
                    px(self.left_width + 120.),
                    px((116. + index as f32 * ROW + offset).max(116.)),
                ),
                window,
                cx,
            );
        }
    }
    fn close_commit_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_context.menu = None;
        self.commit_context.confirmation = None;
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("COMMIT_MENU closed");
        }
        window.focus(&self.commit_context.log_focus);
        cx.notify();
    }
    fn move_commit_context(&mut self, delta: isize, edge: Option<bool>, cx: &mut Context<Self>) {
        let Some(menu) = &self.commit_context.menu else {
            return;
        };
        let items = self.commit_operations(&menu.commit);
        let menu = self.commit_context.menu.as_mut().unwrap();
        if let Some(last) = edge {
            menu.cursor = if last { 0 } else { items.len() - 1 };
        }
        for step in 1..=items.len() {
            let index = (menu.cursor as isize + delta * step as isize)
                .rem_euclid(items.len() as isize) as usize;
            if items[index].enabled {
                menu.cursor = index;
                break;
            }
        }
        cx.notify();
    }
    fn accept_commit_context(&mut self, _: &Accept, window: &mut Window, cx: &mut Context<Self>) {
        if self.commit_context.confirmation.is_some() && self.commit_context.reset_control == 2 {
            self.close_commit_context(window, cx);
            return;
        }
        if let Some(prepared) = self.commit_context.confirmation.take() {
            window.focus(&self.focus);
            self.request(Request::ApplyCommitOperation(prepared), cx);
            cx.notify();
            return;
        }
        let Some(menu) = &self.commit_context.menu else {
            return;
        };
        let item = &self.commit_operations(&menu.commit)[menu.cursor];
        if !item.enabled {
            return;
        }
        let operation = item.operation;
        let commit = menu.commit.clone();
        self.close_commit_context(window, cx);
        self.run_commit_operation(operation, commit.as_ref().clone(), window, cx);
    }
    fn run_commit_operation(
        &mut self,
        operation: Operation,
        commit: Commit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.repo.is_none() {
            return;
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("COMMIT_MENU action={operation:?} id={}", commit.id);
        }
        match operation {
            Operation::Copy => cx.write_to_clipboard(ClipboardItem::new_string(commit.id)),
            Operation::Patch => {
                let root = self.repo.as_ref().unwrap().root.clone();
                let path = cx.prompt_for_new_path(&root, Some("changes.patch"));
                cx.spawn(async move |this, cx| match path.await {
                    Ok(Ok(Some(path))) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.repo.as_ref().is_some_and(|repo| repo.root == root) {
                                this.request(Request::CommitPatch(commit.id, path), cx);
                            }
                        });
                    }
                    Ok(Err(error)) => {
                        let _ = this.update(cx, |this, cx| {
                            this.status = format!("Cannot choose a patch path: {error}");
                            cx.notify();
                        });
                    }
                    _ => {}
                })
                .detach();
            }
            Operation::Checkout => self.request(Request::CheckoutRevision(commit.id), cx),
            Operation::Browse => self.browse_revision(commit.id, window, cx),
            Operation::Compare => self.open_working_comparison(
                rustgit_client::navigation::Branch {
                    reference: commit.id.clone(),
                    name: commit.id[..8].into(),
                    id: commit.id,
                    local: false,
                    tag: false,
                    current: false,
                    upstream: String::new(),
                    ahead: 0,
                    behind: 0,
                },
                window,
                cx,
            ),
            Operation::PushUpTo => {
                self.open_push(Request::PushOpenRevision(commit.id), window, cx);
            }
            Operation::Undo | Operation::Reword => {
                if operation == Operation::Reword
                    && let Some(dialog) = self.commit_context.message_window
                    && dialog
                        .update(cx, |_, window, _| window.activate_window())
                        .is_ok()
                {
                    return;
                }
                let kind = if operation == Operation::Undo {
                    HistoryEdit::Undo
                } else {
                    HistoryEdit::Reword
                };
                self.request(
                    Request::PrepareHistoryEdit(kind, commit.id, self.snapshot.branch.clone()),
                    cx,
                );
            }
            Operation::Branch | Operation::Tag => {
                self.new_reference_at_commit(commit.id, operation == Operation::Tag, window, cx)
            }
            Operation::CherryPick | Operation::Revert | Operation::Reset => self.request(
                Request::PrepareCommitOperation(
                    match operation {
                        Operation::CherryPick => GitOperation::CherryPick,
                        Operation::Revert => GitOperation::Revert,
                        _ => GitOperation::Reset(ResetMode::Mixed),
                    },
                    commit.id,
                    self.snapshot.branch.clone(),
                ),
                cx,
            ),
            Operation::Parent | Operation::Child => {
                self.navigate_adjacent(commit, operation == Operation::Parent, cx);
            }
        }
    }

    fn navigate_adjacent(&mut self, commit: Commit, parent: bool, cx: &mut Context<Self>) {
        let Some(row) = self.selected_commit else {
            return;
        };
        if self.refreshing
            || self
                .selection
                .as_ref()
                .is_none_or(|selected| selected.id != commit.id)
            || self.history.get(row).is_some() && !self.has_adjacent(&commit, parent)
        {
            return;
        }
        if parent
            && self.active_query == rustgit_client::log_filter::Filters::default()
            && let [id] = commit.parents.as_slice()
            && let Some(index) = self.history.position(|item| item.id == *id)
        {
            self.jump_to_history_row(index, cx);
            return;
        }
        let offset = f32::from(self.log_scroll.0.borrow().base_handle.offset().y);
        let position = point(
            px(self.left_width + 120.),
            px((116. + row as f32 * ROW + offset).max(116.)),
        );
        let before = self.epoch;
        self.request(
            Request::LogRelatives {
                row,
                id: commit.id.clone(),
                parent,
            },
            cx,
        );
        if self.epoch != before {
            self.commit_context.navigation = Some(Navigation {
                source: commit.id,
                parent,
                anchor: position,
                target: None,
            });
        }
    }

    pub(super) fn receive_log_relatives(
        &mut self,
        mut rows: Vec<Relative>,
        cx: &mut Context<Self>,
    ) {
        let Some(navigation) = self.commit_context.navigation.take() else {
            return;
        };
        if !self.log_navigation_current(&navigation) {
            return;
        }
        match rows.len() {
            0 => {}
            1 => self.open_relative(navigation, rows.pop().unwrap(), cx),
            _ => {
                if self.watch_diagnostics {
                    rustgit_client::diagnostic!(
                        "LOG_ADJACENT parent={} source={} rows={:?}",
                        navigation.parent,
                        navigation.source,
                        rows.iter()
                            .take(16)
                            .map(|item| item.row)
                            .collect::<Vec<_>>()
                    );
                }
                self.commit_context.adjacent = Some(Adjacent {
                    navigation,
                    rows,
                    selected: 0,
                    scroll: UniformListScrollHandle::new(),
                });
                self.commit_context.focus_adjacent = true;
            }
        }
    }

    fn log_navigation_current(&self, navigation: &Navigation) -> bool {
        !self.busy
            && !self.refreshing
            && !self.diff_open
            && !self.comparison_active
            && !self.commit_preview_active()
            && self.nav.preview.is_none()
            && self
                .selection
                .as_ref()
                .is_some_and(|selected| selected.id == navigation.source)
    }

    fn open_relative(
        &mut self,
        mut navigation: Navigation,
        target: Relative,
        cx: &mut Context<Self>,
    ) {
        if self
            .history
            .get(target.row)
            .is_some_and(|(commit, _)| commit.id == target.id)
        {
            self.jump_to_history_row(target.row, cx);
            return;
        }
        let before = self.epoch;
        self.request(
            Request::LogJump {
                row: target.row,
                id: target.id.clone(),
            },
            cx,
        );
        if self.epoch != before {
            navigation.target = Some(target);
            self.commit_context.navigation = Some(navigation);
        }
    }

    pub(super) fn finish_log_jump(&mut self, cx: &mut Context<Self>) {
        if let Some(navigation) = self.commit_context.navigation.take()
            && self.log_navigation_current(&navigation)
            && let Some(target) = navigation.target
            && self
                .history
                .get(target.row)
                .is_some_and(|(item, _)| item.id == target.id)
        {
            self.jump_to_history_row(target.row, cx);
        }
    }

    fn jump_to_history_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.select_commit(row, cx);
        self.log_scroll.scroll_to_item(row, ScrollStrategy::Center);
    }

    pub(super) fn focus_log_navigation(&mut self, window: &mut Window) {
        if std::mem::take(&mut self.commit_context.focus_rewritten_commit)
            && !self.comparison_active
            && !self.diff_open
            && !self.commit_preview_active()
            && self.nav.preview.is_none()
            && self.popup.is_none()
        {
            window.focus(&self.commit_context.log_focus);
        }
        if std::mem::take(&mut self.commit_context.restore_log_focus)
            && self.commit_context.focus.is_focused(window)
        {
            window.focus(&self.commit_context.log_focus);
        }
        if std::mem::take(&mut self.commit_context.focus_adjacent)
            && self.commit_context.adjacent.is_some()
        {
            if self.commit_context.log_focus.is_focused(window) && self.popup.is_none() {
                window.focus(&self.commit_context.focus);
            } else {
                self.commit_context.cancel_navigation();
            }
        }
    }

    pub(super) fn cancel_log_navigation(&mut self) -> bool {
        let reading = self.commit_context.cancel_navigation();
        if reading {
            if self.epochs[Kind::LogNavigation as usize] == self.epoch {
                self.status.clear();
            }
            self.epoch += 1;
            self.epochs[Kind::LogNavigation as usize] = self.epoch;
            self.worker.cancel_log_navigation(self.epoch);
        }
        reading
    }

    fn move_adjacent(&mut self, step: isize, edge: Option<bool>, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.commit_context.adjacent else {
            return;
        };
        let length = menu.rows.len();
        menu.selected = edge.map_or_else(
            || (menu.selected as isize + step).rem_euclid(length as isize) as usize,
            |last| if last { length - 1 } else { 0 },
        );
        menu.scroll
            .scroll_to_item(menu.selected, ScrollStrategy::Center);
        cx.notify();
    }

    fn dismiss_adjacent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_context.cancel_navigation();
        if self.commit_context.focus.is_focused(window) {
            window.focus(&self.commit_context.log_focus);
        }
        cx.notify();
    }

    fn choose_adjacent(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut popup) = self.commit_context.adjacent.take() else {
            return;
        };
        let index = index.unwrap_or(popup.selected);
        if index >= popup.rows.len() {
            self.commit_context.adjacent = Some(popup);
            return;
        }
        self.dismiss_adjacent(window, cx);
        if self.log_navigation_current(&popup.navigation) {
            self.open_relative(popup.navigation, popup.rows.swap_remove(index), cx);
        }
    }

    pub(super) fn adjacent_commit_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(popup) = &self.commit_context.adjacent else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let width = px(RELATED_WIDTH).min(viewport.width);
        let rows = popup.rows.len().min(RELATED_VISIBLE);
        let height = px(38. + RELATED_ROW * rows as f32);
        div()
            .id("commit-adjacent")
            .absolute()
            .left(
                popup
                    .navigation
                    .anchor
                    .x
                    .clamp(px(0.), viewport.width - width),
            )
            .top(
                popup
                    .navigation
                    .anchor
                    .y
                    .clamp(px(0.), (viewport.height - height).max(px(0.))),
            )
            .w(width)
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(0x43454a))
            .bg(rgb(CHROME))
            .shadow_lg()
            .occlude()
            .track_focus(&self.commit_context.focus)
            .key_context("CommitAdjacent")
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.dismiss_adjacent(window, cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_adjacent(1, None, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.move_adjacent(-1, None, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.move_adjacent(0, Some(false), cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.move_adjacent(0, Some(true), cx)))
            .on_action(
                cx.listener(|this, _: &Accept, window, cx| this.choose_adjacent(None, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &Cancel, window, cx| this.dismiss_adjacent(window, cx)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if let Ok(digit) = event.keystroke.key.parse::<usize>()
                    && digit < 10
                {
                    let index = digit.checked_sub(1).unwrap_or(9);
                    this.choose_adjacent(Some(index), window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .h(px(26.))
                    .px(px(7.))
                    .text_color(rgb(TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if popup.navigation.parent {
                        "Select Parent to Navigate"
                    } else {
                        "Select Child to Navigate"
                    }),
            )
            .child(
                uniform_list(
                    "adjacent-rows",
                    popup.rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        let Some(menu) = &this.commit_context.adjacent else {
                            return Vec::new();
                        };
                        range
                            .map(|index| {
                                let item = &menu.rows[index];
                                div()
                                    .id(("adjacent-row", index))
                                    .w_full()
                                    .h(px(RELATED_ROW))
                                    .px(px(7.))
                                    .rounded(px(4.))
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .when(menu.selected == index, |d| d.bg(rgb(SELECTED)))
                                    .child(
                                        div()
                                            .w(px(16.))
                                            .flex_shrink_0()
                                            .text_color(rgb(MUTED))
                                            .child(if index < 10 {
                                                ((index + 1) % 10).to_string()
                                            } else {
                                                String::new()
                                            }),
                                    )
                                    .child(
                                        div().min_w_0().text_ellipsis().child(adjacent_label(item)),
                                    )
                                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                        if let Some(menu) = &mut this.commit_context.adjacent
                                            && menu.selected != index
                                        {
                                            menu.selected = index;
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.choose_adjacent(Some(index), window, cx)
                                    }))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .with_scrollbar(&popup.scroll)
                .w_full()
                .h(px(RELATED_ROW * rows as f32)),
            )
            .into_any_element()
    }
    pub(super) fn receive_commit_prepared(&mut self, prepared: Prepared, cx: &mut Context<Self>) {
        if !self
            .repo
            .as_ref()
            .is_some_and(|repo| repo.root == prepared.root)
        {
            return;
        }
        if matches!(prepared.operation, GitOperation::Reset(_)) {
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "COMMIT_RESET opened id={} head={} branch={}",
                    prepared.id,
                    prepared.head,
                    prepared.branch
                );
            }
            self.commit_context.reset_control = 0;
            self.commit_context.confirmation = Some(prepared);
            self.commit_context.focus_confirmation = true;
        } else {
            self.request(Request::ApplyCommitOperation(prepared), cx);
        }
        cx.notify();
    }
    pub(super) fn receive_history_edit_availability(
        &mut self,
        id: String,
        availability: (bool, bool),
    ) {
        if let Some(menu) = &mut self.commit_context.menu
            && menu.commit.id == id
        {
            menu.history_edit = availability;
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "COMMIT_MENU edit id={id} head={} editable={}",
                    availability.0,
                    availability.1
                );
            }
        }
    }

    pub(super) fn receive_history_edit(
        &mut self,
        plan: Box<HistoryEditPlan>,
        cx: &mut Context<Self>,
    ) {
        if plan.kind == HistoryEdit::Undo {
            self.request(Request::ApplyHistoryEdit(Arc::from(plan), None), cx);
        } else {
            self.commit_context.pending_message = Some(plan);
            cx.notify();
        }
    }

    pub(super) fn history_edit_applied(
        &mut self,
        outcome: HistoryEditResult,
        cx: &mut Context<Self>,
    ) {
        let message = match outcome {
            HistoryEditResult::Undone { message, paths } => {
                self.checked.extend(paths);
                self.message
                    .update(cx, |editor, cx| editor.set_text(message, false, cx));
                "Undo commit successful"
            }
            HistoryEditResult::Reworded { id } => {
                self.commit_context.rewritten_commit = Some(id);
                self.selection = None;
                self.selected_commit = None;
                self.clear_commit_files();
                "Commit message changed"
            }
        };
        self.status = message.into();
        self.operation_feedback = Some((message.into(), false));
        self.notifications.push_back(message.to_owned().into());
        while self.notifications.len() > 30 {
            self.notifications.pop_front();
        }
        self.request(Request::Refresh, cx);
    }

    pub(super) fn history_refresh_target(&self) -> Option<&str> {
        self.commit_context.rewritten_commit.as_deref().or_else(|| {
            self.selected_commit
                .filter(|&row| row >= LOG_PAGE_SIZE)
                .and(self.selection.as_ref())
                .map(|commit| commit.id.as_str())
        })
    }

    pub(super) fn restore_history_focus(
        &mut self,
        same_repository: bool,
        focus: Option<rustgit_client::worker::HistoryFocus>,
        cx: &mut Context<Self>,
    ) {
        let rewritten = self.commit_context.rewritten_commit.take();
        let Some(focus) = focus.filter(|_| same_repository) else {
            return;
        };
        let wanted = rewritten
            .as_deref()
            .or_else(|| self.selection.as_ref().map(|commit| commit.id.as_str()));
        let commit = &focus.page.commits[focus.row - focus.page.offset];
        let select = wanted == Some(commit.id.as_str());
        self.history.loaded = focus.loaded;
        self.history.has_more = focus.has_more;
        self.history.insert(focus.page);
        if select {
            if rewritten.is_some() {
                self.jump_to_history_row(focus.row, cx);
                self.commit_context.focus_rewritten_commit = true;
            } else {
                self.selected_commit = Some(focus.row);
            }
        }
    }
    pub(super) fn commit_context_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(menu) = &self.commit_context.menu else {
            return div().into_any_element();
        };
        div()
            .id("commit-context")
            .absolute()
            .left(menu.position.x)
            .top(menu.position.y)
            .w(px(337.))
            .py(px(5.))
            .px(px(5.))
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(7.))
            .shadow_lg()
            .occlude()
            .key_context("CommitContext")
            .on_action(cx.listener(Self::commit_new_branch_key))
            .on_action(cx.listener(Self::commit_message_key))
            .track_focus(&self.commit_context.focus)
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.close_commit_context(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_commit_context(1, None, cx)))
            .on_action(
                cx.listener(|this, _: &Previous, _, cx| this.move_commit_context(-1, None, cx)),
            )
            .on_action(cx.listener(|this, _: &First, _, cx| {
                let last = this
                    .commit_context
                    .menu
                    .as_ref()
                    .map_or(1, |menu| this.commit_operations(&menu.commit).len())
                    - 1;
                if let Some(menu) = &mut this.commit_context.menu {
                    menu.cursor = last;
                }
                this.move_commit_context(1, None, cx);
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| {
                if let Some(menu) = &mut this.commit_context.menu {
                    menu.cursor = 0;
                }
                this.move_commit_context(-1, None, cx);
            }))
            .on_action(
                cx.listener(|this, _: &Cancel, window, cx| this.close_commit_context(window, cx)),
            )
            .on_action(cx.listener(Self::accept_commit_context))
            .children(
                self.commit_operations(&menu.commit)
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| {
                        let commit = menu.commit.clone();
                        div()
                            .flex()
                            .flex_col()
                            .when(item.separator, |view| {
                                view.child(div().h(px(1.)).my(px(4.)).mx(px(5.)).bg(rgb(0x393b40)))
                            })
                            .child(
                                div()
                                    .id(index)
                                    .h(px(24.))
                                    .px(px(6.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .rounded(px(4.))
                                    .when(item.enabled && menu.cursor == index, |view| {
                                        view.bg(rgb(SELECTED))
                                    })
                                    .when(!item.enabled, |view| view.opacity(0.4))
                                    .child(div().w(px(16.)).children(match item.operation {
                                        Operation::Copy => Some(icon("copy-revision")),
                                        Operation::Patch => Some(icon("create-patch")),
                                        Operation::CherryPick => Some(icon("cherry-pick")),
                                        Operation::Reset => Some(icon("revert")),
                                        _ => None,
                                    }))
                                    .child(item.label)
                                    .child(div().flex_1())
                                    .child(div().text_color(rgb(MUTED)).child(item.shortcut))
                                    .on_mouse_move(cx.listener(
                                        move |this, event: &MouseMoveEvent, _, cx| {
                                            if let Some(menu) = &mut this.commit_context.menu
                                                && menu.pointer != Some(event.position)
                                            {
                                                menu.pointer = Some(event.position);
                                                if item.enabled && menu.cursor != index {
                                                    menu.cursor = index;
                                                    cx.notify();
                                                }
                                            }
                                        },
                                    ))
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            if !matches!(event, ClickEvent::Mouse(_)) {
                                                return;
                                            }
                                            if item.enabled {
                                                this.close_commit_context(window, cx);
                                                this.run_commit_operation(
                                                    item.operation,
                                                    commit.as_ref().clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        },
                                    )),
                            )
                    }),
            )
            .into_any_element()
    }
    fn reset_control(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.commit_context.reset_control =
            (self.commit_context.reset_control as isize + delta).rem_euclid(3) as usize;
        cx.notify();
    }
    fn reset_mode(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.commit_context.reset_control != 0 {
            return;
        }
        if let Some(prepared) = &mut self.commit_context.confirmation {
            let modes = [
                ResetMode::Soft,
                ResetMode::Mixed,
                ResetMode::Hard,
                ResetMode::Keep,
            ];
            if let GitOperation::Reset(mode) = prepared.operation {
                let index = modes.iter().position(|value| *value == mode).unwrap_or(1);
                prepared.operation =
                    GitOperation::Reset(modes[(index as isize + delta).rem_euclid(4) as usize]);
            }
        }
        cx.notify();
    }
    pub(super) fn focus_commit_confirmation(&mut self, window: &mut Window) {
        if std::mem::take(&mut self.commit_context.focus_confirmation)
            && self.commit_context.confirmation.is_some()
        {
            window.focus(&self.commit_context.focus);
        }
    }
    pub(super) fn commit_confirmation(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(prepared) = &self.commit_context.confirmation else {
            return div().into_any_element();
        };
        let GitOperation::Reset(mode) = prepared.operation else {
            return div().into_any_element();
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
                    .id("commit-reset-dialog")
                    .w(px(540.))
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .rounded(px(8.))
                    .bg(rgb(CHROME))
                    .border_1()
                    .border_color(rgb(0x40434a))
                    .track_focus(&self.commit_context.focus)
                    .key_context("CommitConfirmation")
                    .on_action(cx.listener(|this, _: &Next, _, cx| this.reset_mode(1, cx)))
                    .on_action(cx.listener(|this, _: &Previous, _, cx| this.reset_mode(-1, cx)))
                    .on_action(cx.listener(|this, _: &FocusNext, _, cx| this.reset_control(1, cx)))
                    .on_action(
                        cx.listener(|this, _: &FocusPrevious, _, cx| this.reset_control(-1, cx)),
                    )
                    .on_action(cx.listener(Self::accept_commit_context))
                    .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                        this.close_commit_context(window, cx)
                    }))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Git Reset"))
                    .child(format!(
                        "Reset {} to {}",
                        prepared.branch,
                        &prepared.id[..8]
                    ))
                    .children(
                        [
                            (ResetMode::Soft, "Soft", "Keep staged and working changes."),
                            (
                                ResetMode::Mixed,
                                "Mixed",
                                "Unstage changes and keep working files.",
                            ),
                            (
                                ResetMode::Hard,
                                "Hard",
                                "Discard staged and working changes.",
                            ),
                            (
                                ResetMode::Keep,
                                "Keep",
                                "Keep local changes. Stop if Git cannot keep them.",
                            ),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (value, label, description))| {
                            div()
                                .id(("reset-mode", index))
                                .flex()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .size(px(16.))
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgb(if mode == value { BLUE } else { MUTED }))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(mode == value, |view| {
                                            view.child(
                                                div().size(px(8.)).rounded_full().bg(rgb(BLUE)),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(label)
                                        .child(div().text_color(rgb(MUTED)).child(description)),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(prepared) = &mut this.commit_context.confirmation {
                                        prepared.operation = GitOperation::Reset(value);
                                        this.commit_context.reset_control = 0;
                                    }
                                    cx.notify();
                                }))
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                button("Reset")
                                    .when(self.commit_context.reset_control == 1, |view| {
                                        view.border_color(rgb(BLUE))
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.commit_context.reset_control = 1;
                                        this.accept_commit_context(&Accept, window, cx)
                                    })),
                            )
                            .child(
                                button("Cancel")
                                    .when(self.commit_context.reset_control == 2, |view| {
                                        view.border_color(rgb(BLUE))
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_commit_context(window, cx)
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn adjacent_label(item: &Relative) -> String {
    let short = item.id.get(..8).unwrap_or(&item.id);
    let Some(commit) = &item.description else {
        return short.to_owned();
    };
    let subject = if commit.subject.chars().count() > 40 {
        format!("{}...", commit.subject.chars().take(37).collect::<String>())
    } else {
        commit.subject.clone()
    };
    let author = rustgit_client::log_filter::Author {
        name: commit.author.clone(),
        email: commit.email.clone(),
    }
    .presentation();
    let (date, time) = commit.date.split_once(", ").unwrap_or((&commit.date, ""));
    format!("{short} \"{subject}\" by {author} on {date} at {time}")
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[gpui::test]
    fn context_targets_the_hit_commit_and_restores_log_focus(cx: &mut TestAppContext) {
        let view = cx.add_window(|window, cx| Client::new(None, window, cx));
        view.update(cx, |client, window, cx| {
            client.repo = Some(Repository {
                root: PathBuf::from("context-fixture"),
            });
            let parent = "a".repeat(40);
            let child = "b".repeat(40);
            let commits = vec![
                Commit {
                    id: child.clone(),
                    parents: vec![parent.clone()],
                    subject: "Child".into(),
                    ..Default::default()
                },
                Commit {
                    id: parent.clone(),
                    subject: "Parent".into(),
                    ..Default::default()
                },
            ];
            let graph = rustgit_client::graph::Graph::default().append(&commits);
            client.history.insert(Arc::new(HistoryPage {
                offset: 0,
                commits,
                graph,
            }));
            client.history.loaded = 2;
            client.selected_commit = Some(0);
            client.open_commit_context(1, point(px(100000.), px(100000.)), window, cx);
            assert_eq!(client.selection.as_ref().unwrap().id, parent);
            assert_eq!(client.selected_commit, Some(1));
            let menu = client.commit_context.menu.as_ref().unwrap();
            assert_eq!(menu.commit.id, parent);
            assert!(menu.position.x + px(337.) <= window.viewport_size().width);
            assert!(client.commit_context.focus.is_focused(window));
            assert!(client.has_adjacent(&menu.commit, false));
            client.close_commit_context(window, cx);
            assert!(client.commit_context.menu.is_none());
            assert!(client.commit_context.log_focus.is_focused(window));
            client.commit_context_key(&Open, window, cx);
            assert_eq!(
                client.commit_context.menu.as_ref().unwrap().commit.id,
                parent
            );
        })
        .unwrap();
    }
    #[gpui::test]
    fn menu_disables_dirty_replays_and_keyboard_skips_disabled_items(cx: &mut TestAppContext) {
        let view = cx.add_window(|window, cx| Client::new(None, window, cx));
        view.update(cx, |client, window, cx| {
            client.repo = Some(Repository {
                root: PathBuf::from("context-fixture"),
            });
            client.snapshot.changes.push(rustgit_client::git::Change {
                path: "dirty.txt".into(),
                original_path: None,
                index: b' ',
                worktree: b'M',
            });
            let commit = Commit {
                id: "a".repeat(40),
                ..Default::default()
            };
            let items = client.commit_operations(&commit);
            for operation in [Operation::Revert, Operation::CherryPick] {
                assert!(
                    !items
                        .iter()
                        .find(|item| item.operation == operation)
                        .unwrap()
                        .enabled
                );
            }
            client.commit_context.menu = Some(Menu {
                commit: Arc::new(commit),
                position: point(px(0.), px(0.)),
                cursor: 1,
                pointer: None,
                history_edit: (false, false),
            });
            client.move_commit_context(1, None, cx);
            assert_eq!(client.commit_context.menu.as_ref().unwrap().cursor, 3);
            client.move_commit_context(-1, Some(false), cx); // The edge helper uses direction to select the first item.
            client.close_commit_context(window, cx);
        })
        .unwrap();
    }
}
