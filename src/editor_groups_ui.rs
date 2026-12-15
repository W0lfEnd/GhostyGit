use super::*;
use std::collections::BTreeMap;

#[path = "editor_group_session.rs"]
mod editor_group_session;
#[path = "editor_tab_drag.rs"]
mod editor_tab_drag;
#[path = "editor_tab_limit.rs"]
mod editor_tab_limit;
pub(super) use editor_tab_drag::{StripItem, TabRow};
#[path = "editor_windows_ui.rs"]
mod editor_windows_ui;

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn closing_split_tabs_selects_only_a_surviving_tab_in_that_pane(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, cx| {
                client.editors.groups.panes.insert(
                    1,
                    Pane {
                        tabs: (1..=5)
                            .map(|id| GroupTab {
                                id,
                                pinned: false,
                                view: None,
                                saved_view: Default::default(),
                                _limit: None,
                            })
                            .collect(),
                        selected: 1,
                        scroll: ScrollHandle::new(),
                        floating: None,
                    },
                );
                client.editors.tab_preferences.after_close = AfterClose::Recent;
                client.editors.recent_tabs = vec![1, 5, 2, 9];
                client.take_group_tab(1, 3, cx);
                assert!(client.group_tab_selected(1, 2));
                client.take_group_tab(1, 2, cx);
                assert!(client.group_tab_selected(1, 5));
                client.editors.tab_preferences.after_close = AfterClose::Right;
                client.take_group_tab(1, 5, cx);
                assert!(client.group_tab_selected(1, 4));
                assert!(
                    client.editors.groups.panes[&1]
                        .tabs
                        .iter()
                        .all(|tab| tab.view.is_none())
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn dragged_tabs_respect_the_pin_boundary_in_and_between_strips(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, _| {
                client.editors.order = vec![0, 1, 2, 3, 4];
                client.editors.pinned.insert(1);
                client.editors.pinned.insert(2);
                client.editors.groups.panes.insert(
                    5,
                    Pane {
                        tabs: [(6, true), (7, false)]
                            .into_iter()
                            .map(|(id, pinned)| GroupTab {
                                id,
                                pinned,
                                view: None,
                                saved_view: Default::default(),
                                _limit: None,
                            })
                            .collect(),
                        selected: 0,
                        scroll: ScrollHandle::new(),
                        floating: None,
                    },
                );

                assert_eq!(
                    client.tab_strip_slot(TabTarget::Editor(1), 0, None),
                    (Some(3), true)
                );
                assert_eq!(
                    client.tab_strip_slot(TabTarget::Editor(4), 0, Some(1)),
                    (Some(3), false)
                );
                assert_eq!(
                    client.tab_strip_slot(TabTarget::Group(5, 7), 0, Some(1)),
                    (Some(1), true)
                );
                assert_eq!(
                    client.tab_strip_slot(TabTarget::Group(5, 6), 0, Some(3)),
                    (Some(3), true)
                );
                assert_eq!(
                    client.tab_strip_slot(TabTarget::Group(5, 6), 0, Some(4)),
                    (Some(4), false)
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn split_tabs_share_the_document_and_keep_its_budget_until_the_last_view_closes(
        cx: &mut TestAppContext,
    ) {
        let repo = super::super::tests::fixture("linked-tabs");
        let path = Path::new("tracked.txt");
        std::fs::write(repo.root.join(path), "shared text").unwrap();
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, window, cx| {
                client.receive_editor_file(repo.editor_file(path).unwrap(), cx);
                let source = client.editors.tabs[0].editor.clone();
                let used = client.editors.budget.used();
                client.split_editor_group(TabTarget::Editor(1), false, false, window, cx);
                let split = client.editors.groups.panes[&1].tabs[0]
                    .view
                    .clone()
                    .unwrap();
                assert_ne!(source.entity_id(), split.entity_id());
                assert!(Arc::ptr_eq(
                    &source.read(cx).snapshot(),
                    &split.read(cx).snapshot()
                ));
                assert_eq!(client.editors.budget.used(), used);
                client.close_editor_tab(1, cx);
                assert!(client.editors.closed.is_empty());
                assert!(client.activate_existing_file(path, cx));
                assert_eq!(client.editors.order, [0]);
                client.close_group_tab(1, 1, window, cx);
                assert!(!client.editors.groups.has_splits(PRIMARY));
                assert_eq!(client.editors.closed, [1]);
            })
            .unwrap();
        std::fs::remove_file(repo.root.join(path)).unwrap();
        std::fs::remove_dir(repo.root).unwrap();
    }
}

const PRIMARY: u64 = 0;

#[derive(Default)]
pub(super) struct Groups {
    tree: Node,
    panes: BTreeMap<u64, Pane>,
    windows: BTreeMap<u64, Detached>,
    next_id: u64,
    drag_routes: editor_tab_drag::Routes,
}

enum Node {
    Pane(u64),
    Split {
        id: u64,
        down: bool,
        fraction: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

impl Default for Node {
    fn default() -> Self {
        Self::Pane(PRIMARY)
    }
}

impl Node {
    fn split(&mut self, pane: u64, id: u64, down: bool, leading: bool) -> bool {
        match self {
            Self::Pane(existing) if *existing == pane => {
                let (first, second) = if leading { (id, pane) } else { (pane, id) };
                *self = Self::Split {
                    id,
                    down,
                    fraction: 0.5,
                    first: Box::new(Self::Pane(first)),
                    second: Box::new(Self::Pane(second)),
                };
                true
            }
            Self::Split { first, second, .. } => {
                first.split(pane, id, down, leading) || second.split(pane, id, down, leading)
            }
            _ => false,
        }
    }

    fn remove(&mut self, pane: u64) {
        let Self::Split { first, second, .. } = self else {
            return;
        };
        if matches!(**first, Self::Pane(id) if id == pane) {
            *self = std::mem::take(second.as_mut());
        } else if matches!(**second, Self::Pane(id) if id == pane) {
            *self = std::mem::take(first.as_mut());
        } else {
            first.remove(pane);
            second.remove(pane);
        }
    }

    fn parent(&mut self, pane: u64) -> Option<&mut Self> {
        let Self::Split { first, second, .. } = self else {
            return None;
        };
        if matches!(**first, Self::Pane(id) if id == pane)
            || matches!(**second, Self::Pane(id) if id == pane)
        {
            return Some(self);
        }
        let Self::Split { first, second, .. } = self else {
            unreachable!()
        };
        first.parent(pane).or_else(|| second.parent(pane))
    }

    fn opposite(&self, pane: u64) -> Option<u64> {
        let Self::Split { first, second, .. } = self else {
            return None;
        };
        match (&**first, &**second) {
            (Self::Pane(a), Self::Pane(b)) if *a == pane => Some(*b),
            (Self::Pane(a), Self::Pane(b)) if *b == pane => Some(*a),
            _ => first.opposite(pane).or_else(|| second.opposite(pane)),
        }
    }

    fn fraction_mut(&mut self, target: u64) -> Option<&mut f32> {
        match self {
            Self::Split { id, fraction, .. } if *id == target => Some(fraction),
            Self::Split { first, second, .. } => first
                .fraction_mut(target)
                .or_else(|| second.fraction_mut(target)),
            _ => None,
        }
    }

    fn leaves(&self, result: &mut Vec<u64>) {
        match self {
            Self::Pane(id) => result.push(*id),
            Self::Split { first, second, .. } => {
                first.leaves(result);
                second.leaves(result);
            }
        }
    }

    fn first_group(&self) -> u64 {
        match self {
            Self::Pane(id) => *id,
            Self::Split { first, .. } => first.first_group(),
        }
    }
}

struct Detached {
    tree: Node,
    active: u64,
    bounds: [f32; 4],
    handle: Option<WindowHandle<editor_windows_ui::EditorWindow>>,
    opening: bool,
}

struct Pane {
    tabs: Vec<GroupTab>,
    selected: usize,
    scroll: ScrollHandle,
    floating: Option<u64>,
}

struct GroupTab {
    id: u64,
    view: Option<Entity<Editor>>,
    saved_view: rustgit_client::editor_session::View,
    pinned: bool,
    _limit: Option<Subscription>,
}

struct TabPlacement {
    before: Option<u64>,
    pinned: bool,
}

impl Groups {
    pub(super) fn open_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.panes
            .values()
            .flat_map(|pane| pane.tabs.iter().map(|tab| tab.id))
    }

    pub(super) fn contains_tab(&self, id: u64) -> bool {
        self.panes
            .values()
            .any(|pane| pane.tabs.iter().any(|tab| tab.id == id))
    }

    pub(super) fn ids(&self, group: u64) -> impl Iterator<Item = u64> + Clone + '_ {
        self.panes
            .get(&group)
            .into_iter()
            .flat_map(|pane| pane.tabs.iter().map(|tab| tab.id))
    }

    pub(super) fn pinned(&self, group: u64, id: u64) -> bool {
        self.panes
            .get(&group)
            .is_some_and(|pane| pane.tabs.iter().any(|tab| tab.id == id && tab.pinned))
    }

    fn window_id(&self, group: u64) -> Option<u64> {
        self.panes.get(&group)?.floating
    }

    fn window_handle(&self, group: u64) -> Option<WindowHandle<editor_windows_ui::EditorWindow>> {
        self.windows.get(&self.window_id(group)?)?.handle
    }

    fn activate_group(&mut self, group: u64) {
        if let Some(window) = self
            .window_id(group)
            .and_then(|id| self.windows.get_mut(&id))
        {
            window.active = group;
        }
    }

    fn tree_for(&self, group: u64) -> &Node {
        self.window_id(group)
            .map_or(&self.tree, |id| &self.windows[&id].tree)
    }

    fn tree_for_mut(&mut self, group: u64) -> &mut Node {
        match self.window_id(group) {
            Some(id) => &mut self.windows.get_mut(&id).expect("detached window").tree,
            None => &mut self.tree,
        }
    }

    fn fraction_mut(&mut self, id: u64) -> Option<&mut f32> {
        self.tree.fraction_mut(id).or_else(|| {
            self.windows
                .values_mut()
                .find_map(|window| window.tree.fraction_mut(id))
        })
    }

    pub(super) fn has_splits(&self, group: u64) -> bool {
        matches!(self.tree_for(group), Node::Split { .. })
    }

    pub(super) fn has_opposite(&self, group: u64) -> bool {
        self.tree_for(group).opposite(group).is_some()
    }
}

impl Client {
    pub(super) fn has_pinned_tab_row(&self, group: u64) -> bool {
        self.editors.tab_preferences.pinned_row
            && self.editors.tab_preferences.placement != Placement::Hidden
            && self.tab_pins(group).any(|(_, pinned)| pinned)
    }

    pub(super) fn regular_tab_row(&self, group: u64) -> TabRow {
        if self.has_pinned_tab_row(group) {
            TabRow::Regular
        } else {
            TabRow::All
        }
    }

    pub(super) fn reveal_tab(&self, group: u64, id: u64) {
        let row = self.regular_tab_row(group);
        if group == PRIMARY {
            if let Some(index) = self
                .editors
                .order
                .iter()
                .copied()
                .filter(|tab| row.contains(self.editors.pinned.contains(tab)))
                .position(|tab| tab == id)
            {
                self.editors.tab_scroll.scroll_to_item(index);
            }
        } else if let Some(pane) = self.editors.groups.panes.get(&group)
            && let Some(index) = pane
                .tabs
                .iter()
                .filter(|tab| row.contains(tab.pinned))
                .position(|tab| tab.id == id)
        {
            pane.scroll.scroll_to_item(index);
        }
    }

    fn tab_pins(&self, group: u64) -> impl Iterator<Item = (u64, bool)> + '_ {
        let primary = self
            .editors
            .order
            .iter()
            .copied()
            .filter(move |&id| group == PRIMARY && id != 0)
            .map(|id| (id, self.editors.pinned.contains(&id)));
        let pane = self
            .editors
            .groups
            .panes
            .get(&group)
            .into_iter()
            .flat_map(|pane| pane.tabs.iter().map(|tab| (tab.id, tab.pinned)));
        primary.chain(pane)
    }

    fn pin_boundary(&self, group: u64, omit: u64) -> Option<u64> {
        self.tab_pins(group)
            .find_map(|(id, pinned)| (id != omit && !pinned).then_some(id))
    }

    fn slot_for_pin(
        &self,
        group: u64,
        before: Option<u64>,
        pinned: bool,
        omit: u64,
    ) -> Option<u64> {
        let mut slots = self
            .tab_pins(group)
            .filter(|(id, _)| *id != omit)
            .peekable();
        let before = if group == PRIMARY && before == Some(0) {
            slots.peek().map(|(id, _)| *id)
        } else {
            before
        };
        let next_pinned = slots
            .find(|(id, _)| Some(*id) == before)
            .is_some_and(|(_, pinned)| pinned);
        if pinned == next_pinned {
            before
        } else {
            self.pin_boundary(group, omit)
        }
    }

    fn tab_strip_slot(
        &self,
        target: TabTarget,
        group: u64,
        before: Option<u64>,
    ) -> (Option<u64>, bool) {
        let Some(id) = target.file_id() else {
            return (before, false);
        };
        let pinned = self.tab_pinned(target);
        if target.group() == group {
            return (self.slot_for_pin(group, before, pinned, id), pinned);
        }
        let mut slots = self
            .tab_pins(group)
            .filter(|(other, _)| *other != id)
            .peekable();
        let first = slots.peek().map(|(id, _)| *id);
        let before = if group == PRIMARY && before == Some(0) {
            first
        } else {
            before
        };
        let mut previous_pinned = false;
        let mut next_pinned = false;
        for (other, is_pinned) in slots {
            if Some(other) == before {
                next_pinned = is_pinned;
                break;
            }
            previous_pinned = is_pinned;
        }
        let pinned = next_pinned || pinned && (before == first || previous_pinned);
        (self.slot_for_pin(group, before, pinned, id), pinned)
    }

    fn tab_row_slot(
        &self,
        target: TabTarget,
        group: u64,
        row: TabRow,
        before: Option<u64>,
    ) -> (Option<u64>, bool) {
        if row == TabRow::All || target.file_id().is_none() {
            return self.tab_strip_slot(target, group, before);
        }
        let pinned = row == TabRow::Pinned;
        (
            self.slot_for_pin(group, before, pinned, target.file_id().expect("file tab")),
            pinned,
        )
    }

    pub(super) fn toggle_tab_pin(&mut self, target: TabTarget, cx: &mut Context<Self>) {
        let Some(id) = target.file_id() else {
            return;
        };
        let group = target.group();
        let boundary = self.pin_boundary(group, id);
        let pinned = !self.tab_pinned(target);
        if group == PRIMARY {
            if pinned {
                self.editors.pinned.insert(id);
            } else {
                self.editors.pinned.remove(&id);
            }
            self.reorder_editor_tab(id, boundary, cx);
        } else if let Some(pane) = self.editors.groups.panes.get_mut(&group) {
            if let Some(tab) = pane.tabs.iter_mut().find(|tab| tab.id == id) {
                tab.pinned = pinned;
            }
            pane.move_tab(id, boundary);
        }
        self.reveal_tab(group, id);
    }

    fn source_editor(&self, id: u64) -> Option<&Entity<Editor>> {
        self.editors
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| &tab.editor)
            .or_else(|| {
                self.editors
                    .revision_tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| &tab.editor)
            })
    }

    pub(super) fn can_split_tab(&self, target: TabTarget) -> bool {
        target.file_id().is_some_and(|id| {
            self.source_editor(id).is_some() || self.editors.session.files.contains_key(&id)
        }) && self.editors.pending.is_none()
            && !self.has_editor_conflict()
    }

    pub(super) fn can_move_split_tab(&self, target: TabTarget) -> bool {
        self.can_split_tab(target)
            && if let TabTarget::Group(group, _) = target {
                self.editors.groups.ids(group).take(2).count() == 2
            } else {
                self.editors.order.len() > 1
            }
    }

    fn linked_tab(&self, target: TabTarget, cx: &mut Context<Self>) -> Option<GroupTab> {
        let id = target.file_id()?;
        let (source, saved_view, pinned) = match target {
            TabTarget::Group(group, _) => {
                let tab = self
                    .editors
                    .groups
                    .panes
                    .get(&group)?
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)?;
                (tab.view.as_ref(), tab.saved_view, tab.pinned)
            }
            _ => (
                self.source_editor(id),
                self.editors
                    .session
                    .views
                    .get(&id)
                    .copied()
                    .unwrap_or_default(),
                self.editors.pinned.contains(&id),
            ),
        };
        let state = source.map_or(saved_view, |editor| editor.read(cx).session_view());
        let mut tab = GroupTab {
            id,
            view: None,
            saved_view: state,
            pinned,
            _limit: None,
        };
        self.load_group_view(&mut tab, cx);
        Some(tab)
    }

    fn load_group_view(&self, tab: &mut GroupTab, cx: &mut Context<Self>) {
        let Some(source) = self.source_editor(tab.id) else {
            return;
        };
        let document = source.read(cx).document();
        let view = cx.new(|cx| {
            let mut editor = Editor::from_document(document, cx).with_line_numbers();
            editor.restore_session_view(tab.saved_view);
            editor
        });
        let limit = cx.subscribe(&view, |this, _, _: &crate::input::LimitReached, cx| {
            this.report_push_error("The editor text limit is 2 MiB per file and 16 MiB in total. Close a file tab or reduce the text.".into(), cx);
        });
        tab.view = Some(view);
        tab._limit = Some(limit);
    }

    pub(super) fn split_editor_group(
        &mut self,
        target: TabTarget,
        down: bool,
        move_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_split_tab(target) || move_tab && !self.can_move_split_tab(target) {
            return;
        }
        self.split_editor_at(
            target,
            target.group(),
            if down {
                editor_tab_drag::Side::Bottom
            } else {
                editor_tab_drag::Side::Right
            },
            move_tab,
            window,
            cx,
        );
    }

    fn split_editor_at(
        &mut self,
        target: TabTarget,
        destination: u64,
        side: editor_tab_drag::Side,
        move_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editors.groups.panes.len() >= rustgit_client::editor_session::GROUP_LIMIT {
            self.report_push_error(
                "Close an editor pane before opening another pane.".into(),
                cx,
            );
            return;
        }
        let Some(tab) = self.linked_tab(target, cx) else {
            return;
        };
        let source_group = target.group();
        let groups = &mut self.editors.groups;
        groups.next_id += 1;
        let group = groups.next_id;
        let down = side.vertical();
        let floating = groups.window_id(destination);
        if !groups
            .tree_for_mut(destination)
            .split(destination, group, down, side.leading())
        {
            return;
        }
        let focus = tab
            .view
            .as_ref()
            .map(|editor| editor.read(cx).focus.clone());
        let id = tab.id;
        groups.panes.insert(
            group,
            Pane {
                tabs: vec![tab],
                selected: 0,
                scroll: ScrollHandle::new(),
                floating,
            },
        );
        groups.activate_group(group);
        if move_tab {
            self.remove_from_group(source_group, id, cx);
        }
        self.note_tab_visit(id);
        self.editors.editor_focus_pending = false;
        if let Some(focus) = focus {
            window.focus(&focus);
        } else {
            self.editors.group_focus_pending = Some(group);
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "EDITOR_SPLIT group={group} source={source_group} id={id} down={down} moved={move_tab}"
            );
        }
        cx.notify();
    }

    fn remove_from_group(&mut self, group: u64, id: u64, cx: &mut Context<Self>) {
        if group == PRIMARY {
            self.hide_editor_tab(id, cx);
        } else {
            self.take_group_tab(group, id, cx);
        }
    }

    fn take_group_tab(&mut self, group: u64, id: u64, cx: &mut Context<Self>) -> Option<GroupTab> {
        let editors = &mut self.editors;
        let groups = &mut editors.groups;
        let pane = groups.panes.get_mut(&group)?;
        let index = pane.tabs.iter().position(|tab| tab.id == id)?;
        let was_selected = pane.selected == index;
        let next = if was_selected {
            tab_after_close(
                editors.tab_preferences.after_close,
                &editors.recent_tabs,
                pane.tabs.iter().map(|tab| tab.id),
                id,
            )
        } else {
            Some(pane.tabs[pane.selected].id)
        };
        let tab = pane.tabs.remove(index);
        if pane.tabs.is_empty() {
            let detached = pane.floating;
            groups.panes.remove(&group);
            groups.drag_routes.remove(group);
            if let Some(id) = detached {
                let window = groups.windows.get_mut(&id).expect("detached window");
                if matches!(window.tree, Node::Pane(_)) {
                    let handle = groups.windows.remove(&id).and_then(|window| window.handle);
                    if let Some(handle) = handle {
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        });
                    }
                } else {
                    window.tree.remove(group);
                    if window.active == group {
                        window.active = window.tree.first_group();
                    }
                }
            } else {
                groups.tree.remove(group);
            }
        } else if let Some(next) = next {
            pane.selected = pane
                .tabs
                .iter()
                .position(|tab| tab.id == next)
                .expect("remaining tab");
            if was_selected {
                self.reveal_tab(group, next);
            }
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "EDITOR_GROUP remaining group={group} active={next} closed={id}"
                );
            }
        }
        Some(tab)
    }

    pub(super) fn forget_group_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        while let Some((&group, _)) = self
            .editors
            .groups
            .panes
            .iter()
            .find(|(_, pane)| pane.tabs.iter().any(|tab| tab.id == id))
        {
            self.take_group_tab(group, id, cx);
        }
    }

    fn select_group_tab(
        &mut self,
        group: u64,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if group == PRIMARY {
            self.activate_editor_tab(id, cx);
        } else if let Some(pane) = self.editors.groups.panes.get_mut(&group)
            && let Some(index) = pane.tabs.iter().position(|tab| tab.id == id)
        {
            pane.selected = index;
            let focus = pane.tabs[index]
                .view
                .as_ref()
                .map(|view| view.read(cx).focus.clone());
            self.editors.groups.activate_group(group);
            self.note_tab_visit(id);
            self.reveal_tab(group, id);
            self.editors.editor_focus_pending = false;
            if let Some(focus) = focus {
                window.focus(&focus);
            } else {
                self.editors.group_focus_pending = Some(group);
            }
            cx.notify();
        }
    }

    pub(super) fn focus_open_group_tab(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if self.editors.order.contains(&id) {
            return false;
        }
        let Some((&group, pane)) = self
            .editors
            .groups
            .panes
            .iter_mut()
            .find(|(_, pane)| pane.tabs.iter().any(|tab| tab.id == id))
        else {
            return false;
        };
        pane.selected = pane
            .tabs
            .iter()
            .position(|tab| tab.id == id)
            .expect("open tab");
        let focus = pane.tabs[pane.selected]
            .view
            .as_ref()
            .map(|editor| editor.read(cx).focus.clone());
        self.editors.groups.activate_group(group);
        self.note_tab_visit(id);
        self.reveal_tab(group, id);
        if let Some(handle) = self.editors.groups.window_handle(group) {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| {
                    window.activate_window();
                    if let Some(focus) = focus {
                        window.focus(&focus);
                    }
                });
            });
        }
        self.editors.group_focus_pending = Some(group);
        self.editors.editor_focus_pending = false;
        cx.notify();
        true
    }

    fn focused_group(&self, window: &Window, cx: &App) -> Option<(u64, u64)> {
        self.editors.groups.panes.iter().find_map(|(&group, pane)| {
            let tab = &pane.tabs[pane.selected];
            tab.view
                .as_ref()
                .filter(|editor| editor.read(cx).focus.is_focused(window))
                .map(|_| (group, tab.id))
        })
    }

    pub(super) fn group_tab_selected(&self, group: u64, id: u64) -> bool {
        self.editors
            .groups
            .panes
            .get(&group)
            .is_some_and(|pane| pane.tabs[pane.selected].id == id)
    }

    pub(super) fn selected_group_file_view(&self, id: u64) -> Option<Entity<Editor>> {
        self.editors.groups.panes.values().find_map(|pane| {
            let tab = pane.tabs.get(pane.selected)?;
            (tab.id == id).then(|| tab.view.clone()).flatten()
        })
    }

    pub(super) fn cycle_group_tab(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((group, _)) = self.focused_group(window, cx) else {
            return false;
        };
        let pane = &self.editors.groups.panes[&group];
        let next = (pane.selected as isize + delta).rem_euclid(pane.tabs.len() as isize) as usize;
        self.select_group_tab(group, pane.tabs[next].id, window, cx);
        true
    }

    pub(super) fn close_focused_group_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((group, id)) = self.focused_group(window, cx) else {
            return false;
        };
        self.close_group_tab(group, id, window, cx);
        true
    }

    pub(super) fn close_group_tab(
        &mut self,
        group: u64,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editors.pending.is_some() || self.has_editor_conflict() {
            return;
        }
        let focused = self.focused_group(window, cx) == Some((group, id));
        let detached = self.editors.groups.window_id(group);
        if !self.close_group_tab_model(group, id, cx) {
            return;
        }
        if focused {
            let groups = &self.editors.groups;
            let next = groups.panes.get(&group).map(|_| group).or_else(|| {
                detached
                    .and_then(|id| groups.windows.get(&id))
                    .map(|window| window.active)
            });
            if let Some(next) = next {
                let pane = &groups.panes[&next];
                self.select_group_tab(next, pane.tabs[pane.selected].id, window, cx);
            } else {
                self.editors.editor_focus_pending = true;
            }
        }
        cx.notify();
    }

    fn close_group_tab_model(&mut self, group: u64, id: u64, cx: &mut Context<Self>) -> bool {
        if self.take_group_tab(group, id, cx).is_none() {
            return false;
        }
        if !self.editors.groups.contains_tab(id) && !self.editors.order.contains(&id) {
            self.editors.order.push(id);
            self.close_editor_tab(id, cx);
        }
        true
    }

    pub(super) fn opposite_editor_group(
        &mut self,
        target: TabTarget,
        move_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_split_tab(target) {
            return;
        }
        if let Some(destination) = self
            .editors
            .groups
            .tree_for(target.group())
            .opposite(target.group())
        {
            self.transfer_group_tab(target, destination, None, move_tab, window, cx);
        }
    }

    fn transfer_group_tab(
        &mut self,
        target: TabTarget,
        destination: u64,
        placement: Option<TabPlacement>,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = target.file_id() else {
            return;
        };
        let source = target.group();
        if source == destination {
            return;
        }
        if !self.can_split_tab(target) {
            return;
        }
        let pinned = placement
            .as_ref()
            .map_or_else(|| self.tab_pinned(target), |slot| slot.pinned);
        let before = self.slot_for_pin(
            destination,
            placement.as_ref().and_then(|slot| slot.before),
            pinned,
            id,
        );
        if destination == PRIMARY {
            let existing = self.editors.order.contains(&id);
            if !existing {
                if let Some(tab) = self
                    .editors
                    .groups
                    .panes
                    .get(&source)
                    .and_then(|pane| pane.tabs.iter().find(|tab| tab.id == id))
                {
                    let state = tab
                        .view
                        .as_ref()
                        .map_or(tab.saved_view, |view| view.read(cx).session_view());
                    if let Some(editor) = self.source_editor(id).cloned() {
                        editor.update(cx, |editor, _| editor.restore_session_view(state));
                    } else {
                        self.editors.session.views.insert(id, state);
                    }
                }
                let position = before
                    .and_then(|other| self.editors.order.iter().position(|tab| *tab == other))
                    .unwrap_or(self.editors.order.len());
                self.editors.order.insert(position, id);
            }
            if !existing || placement.is_some() {
                if pinned {
                    self.editors.pinned.insert(id);
                } else {
                    self.editors.pinned.remove(&id);
                }
            }
            if existing && placement.is_some() {
                self.reorder_editor_tab(id, before, cx);
            }
        } else {
            let Some(pane) = self.editors.groups.panes.get(&destination) else {
                return;
            };
            if !pane.tabs.iter().any(|tab| tab.id == id) {
                let tab = if remove && source != PRIMARY {
                    self.take_group_tab(source, id, cx)
                } else {
                    self.linked_tab(target, cx)
                };
                let Some(mut tab) = tab else {
                    return;
                };
                tab.pinned = pinned;
                let pane = self
                    .editors
                    .groups
                    .panes
                    .get_mut(&destination)
                    .expect("destination pane");
                let position = before
                    .and_then(|other| pane.tabs.iter().position(|tab| tab.id == other))
                    .unwrap_or(pane.tabs.len());
                pane.tabs.insert(position, tab);
            } else if placement.is_some() {
                let pane = self
                    .editors
                    .groups
                    .panes
                    .get_mut(&destination)
                    .expect("destination pane");
                let tab = pane
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.id == id)
                    .expect("existing destination tab");
                tab.pinned = pinned;
                pane.move_tab(id, before);
            }
        }
        if remove {
            self.remove_from_group(source, id, cx);
        }
        self.select_group_tab(destination, id, window, cx);
        self.trim_editor_tabs(destination, id, cx);
    }

    pub(super) fn change_group_orientation(&mut self, target: TabTarget, cx: &mut Context<Self>) {
        if let Some(Node::Split { down, .. }) = self
            .editors
            .groups
            .tree_for_mut(target.group())
            .parent(target.group())
        {
            *down = !*down;
            cx.notify();
        }
    }

    pub(super) fn unsplit_editor_groups(
        &mut self,
        target: TabTarget,
        all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = target.group();
        let mut panes = Vec::new();
        let destination = if all {
            self.editors.groups.tree_for(group).leaves(&mut panes);
            if panes.contains(&PRIMARY) {
                PRIMARY
            } else {
                group
            }
        } else {
            let Some(parent) = self.editors.groups.tree_for_mut(group).parent(group) else {
                return;
            };
            parent.leaves(&mut panes);
            if panes.contains(&PRIMARY) {
                PRIMARY
            } else {
                group
            }
        };
        for source in panes.into_iter().filter(|&source| source != destination) {
            let tabs: Vec<_> = if source == PRIMARY {
                self.editors
                    .order
                    .iter()
                    .copied()
                    .filter(|id| self.source_editor(*id).is_some())
                    .collect()
            } else {
                self.editors.groups.ids(source).collect()
            };
            for id in tabs {
                let source_tab = if source == PRIMARY {
                    TabTarget::Editor(id)
                } else {
                    TabTarget::Group(source, id)
                };
                self.transfer_group_tab(source_tab, destination, None, true, window, cx);
            }
        }
        if let Some(id) = target.file_id() {
            self.select_group_tab(destination, id, window, cx);
        }
        cx.notify();
    }

    pub(super) fn prepare_group_editors(
        &mut self,
        detached: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.materialize_selected_group_views(detached, cx);
        for pane in self
            .editors
            .groups
            .panes
            .values()
            .filter(|pane| pane.floating == detached)
        {
            for (index, tab) in pane.tabs.iter().enumerate() {
                let Some(view) = &tab.view else {
                    continue;
                };
                let read_only = self
                    .source_editor(tab.id)
                    .is_none_or(|editor| editor.read(cx).is_read_only());
                if index != pane.selected || view.read(cx).is_read_only() != read_only {
                    view.update(cx, |editor, _| {
                        if index != pane.selected {
                            editor.suspend_rendering();
                        }
                        editor.set_read_only(read_only);
                    });
                }
            }
        }
        if let Some(group) = self.editors.group_focus_pending
            && let Some(pane) = self.editors.groups.panes.get(&group)
            && pane.floating == detached
            && let Some(view) = &pane.tabs[pane.selected].view
        {
            window.focus(&view.read(cx).focus);
            self.editors.group_focus_pending = None;
        }
    }

    pub(in crate::ui) fn resize_editor_group(
        &mut self,
        id: u64,
        down: bool,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let axis = if down {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        let length = f32::from(bounds.size.along(axis));
        let offset = f32::from((position - bounds.origin).along(axis));
        if length > 0.
            && let Some(fraction) = self.editors.groups.fraction_mut(id)
        {
            *fraction = (offset / length).clamp(0.15, 0.85);
            cx.notify();
        }
    }

    pub(in crate::ui) fn editor_workspace(&self, main: Div, cx: &mut Context<Self>) -> AnyElement {
        self.render_editor_node(&self.editors.groups.tree, &mut Some(main), cx)
    }

    fn render_editor_node(
        &self,
        node: &Node,
        main: &mut Option<Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            Node::Pane(PRIMARY) => main.take().expect("primary editor pane").into_any_element(),
            Node::Pane(group) => {
                self.render_editor_group(*group, &self.editors.groups.panes[group], cx)
            }
            Node::Split {
                id,
                down,
                fraction,
                first,
                second,
            } => {
                let id = *id;
                let down = *down;
                let bounds = Rc::new(Cell::new(None));
                let measure = bounds.clone();
                let item = |factor, content| {
                    let mut view = div().flex_1().min_w_0().min_h_0().flex().child(content);
                    view.style().flex_grow = Some(factor);
                    view
                };
                div()
                    .id(("editor-group-split", id))
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(down, |view| view.flex_col())
                    .child(
                        canvas(move |area, _, _| measure.set(Some(area)), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    .child(item(*fraction, self.render_editor_node(first, main, cx)))
                    .child(
                        div()
                            .id(("editor-group-divider", id))
                            .flex_shrink_0()
                            .when(down, |view| view.h(px(4.)).w_full().cursor_row_resize())
                            .when(!down, |view| view.w(px(4.)).h_full().cursor_col_resize())
                            .hover(|view| view.bg(rgb(0x393b40)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    if let Some(bounds) = bounds.get() {
                                        if event.click_count == 2
                                            && let Some(fraction) =
                                                this.editors.groups.fraction_mut(id)
                                        {
                                            *fraction = 0.5;
                                        } else {
                                            this.split = Some(Split::EditorGroup(id, down, bounds));
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                }),
                            ),
                    )
                    .child(item(
                        1. - fraction,
                        self.render_editor_node(second, main, cx),
                    ))
                    .into_any_element()
            }
        }
    }

    fn render_group_tabs(
        &self,
        group: u64,
        pane: &Pane,
        row: TabRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preferences = self.editors.tab_preferences;
        let names = self.open_tab_names();
        let items = self.tab_strip_plan(group, row, cx).items(
            pane.tabs
                .iter()
                .enumerate()
                .filter(|(_, tab)| row.contains(tab.pinned))
                .map(|(i, tab)| (tab.id, (i, tab))),
        );
        let tabs = items.map(|(item, data)| {
                let id = match item {
                    StripItem::Placeholder(before) => return self.tab_drop_placeholder(group, row, before),
                    StripItem::Tab(id) => id,
                };
                let (index, tab) = data.expect("measured tab contents");
                let target = TabTarget::Group(group, id);
                let path = self.tab_path(target);
                let color = self.editor_tab_text_color(path.filter(|_| pane.selected == index));
                let title = path
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let title = self.tab_display_title(path, title.into(), &names);
                let tooltip = preferences.tooltips.then_some(path).flatten()
                    .map(|path| SharedString::from(path.to_string_lossy().into_owned()));
                let drag = DraggedTab {
                    id,
                    group,
                    title: title.clone(),
                };
                let label = editor_tab_strip::Label {
                    title,
                    icon: preferences.icons.then(|| path.map_or("file", file_icon_name)),
                    close: (preferences.close_button != CloseButton::Hidden)
                        .then(|| self.close_tab_control(target, cx)),
                    close_left: preferences.close_button == CloseButton::Left,
                    modified: preferences.mark_modified && self.editors.tabs.iter()
                        .any(|tab| tab.id == id && tab.dirty),
                    pinned: tab.pinned,
                };
                let view = div()
                    .id(("group-tab", id))
                    .relative()
                    .child(self.measure_tab_slot(group, row, item))
                    .when(self.watch_diagnostics, |tab| {
                        tab.child(
                            canvas(
                                |area, _, _| area,
                                move |area, _, _, _| {
                                    rustgit_client::diagnostic!(
                                        "EDITOR_GROUP_TAB group={group} id={id} x={} y={} width={} height={}",
                                        f32::from(area.origin.x),
                                        f32::from(area.origin.y),
                                        f32::from(area.size.width),
                                        f32::from(area.size.height)
                                    );
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
                    .block_mouse_except_scroll()
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .bg(rgb(if pane.selected == index { 0x24395e } else { PANEL }))
                    .border_1()
                    .border_color(rgb(if pane.selected == index {
                        0x315385
                    } else {
                        PANEL
                    }))
                    .text_color(rgb(color))
                    .when_some(tooltip, |tab, path| tab.tooltip(move |_, cx| cx.new(|_| Hint(path.clone())).into()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_group_tab(group, id, window, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_tab_context(target, event.position, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_group_tab(group, id, window, cx);
                        }),
                    )
                    .on_drag(drag, self.editor_tab_drag_start());
                editor_tab_strip::Slot { view, label: Some(label), width: px(240.) }
            });
        editor_tab_strip::render(
            row,
            tabs,
            (
                if row == TabRow::Pinned {
                    "group-pinned-tabs"
                } else {
                    "group-tabs"
                },
                group,
            )
                .into(),
            &pane.scroll,
            "group-tabs-scrollbar",
        )
    }

    pub(super) fn tab_bar_row(&self, group: u64, row: TabRow, adjacent: bool) -> Div {
        let bottom = self.editor_tab_placement() == Placement::Bottom;
        div()
            .relative()
            .h(px(42.))
            .px(px(8.))
            .flex()
            .items_center()
            .flex_shrink_0()
            .when(adjacent && bottom, |view| view.border_t_1())
            .when(adjacent && !bottom, |view| view.border_b_1())
            .border_color(rgb(BORDER))
            .child(self.measure_tab_row(group, row))
    }

    fn render_editor_group(&self, group: u64, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let placement = self.editor_tab_placement();
        let separate_pins = self.has_pinned_tab_row(group);
        let regular = placement != Placement::Hidden
            && (!separate_pins || pane.tabs.iter().any(|tab| !tab.pinned));
        panel()
            .id(("editor-group", group))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(placement == Placement::Bottom, |view| {
                view.flex_col_reverse()
            })
            .child(
                div()
                    .id(("group-tab-strip", group))
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .when(placement == Placement::Bottom, |view| {
                        view.flex_col_reverse()
                    })
                    .child(self.editor_tab_drop_surface(group, cx))
                    .when(separate_pins, |view| {
                        view.child(
                            self.tab_bar_row(group, TabRow::Pinned, !regular)
                                .child(self.render_group_tabs(group, pane, TabRow::Pinned, cx)),
                        )
                    })
                    .when(regular, |view| {
                        let row = self.regular_tab_row(group);
                        view.child(
                            self.tab_bar_row(group, row, true)
                                .child(self.render_group_tabs(group, pane, row, cx)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .relative()
                    .font_family("JetBrains Mono")
                    .when_some(pane.tabs[pane.selected].view.clone(), |d, editor| {
                        d.child(editor)
                    })
                    .when(pane.tabs[pane.selected].view.is_none(), |d| {
                        d.child(self.session_loading(pane.tabs[pane.selected].id, cx))
                    })
                    .child(self.editor_tab_content_drop_surface(group, cx)),
            )
            .into_any_element()
    }

    fn drop_into_tab_strip(
        &mut self,
        target: TabTarget,
        destination: u64,
        row: TabRow,
        before: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (before, pinned) = self.tab_row_slot(target, destination, row, before);
        if target.group() == destination {
            let id = target.file_id().unwrap_or(0);
            if destination == PRIMARY {
                if pinned {
                    self.editors.pinned.insert(id);
                } else {
                    self.editors.pinned.remove(&id);
                }
                self.reorder_editor_tab(id, before, cx);
                cx.notify();
            } else if let Some(pane) = self.editors.groups.panes.get_mut(&destination) {
                if let Some(tab) = pane.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.pinned = pinned;
                }
                pane.move_tab(id, before);
                self.select_group_tab(destination, id, window, cx);
            }
            return;
        }
        self.transfer_group_tab(
            target,
            destination,
            Some(TabPlacement { before, pinned }),
            true,
            window,
            cx,
        );
    }
}

impl Pane {
    fn move_tab(&mut self, id: u64, before: Option<u64>) {
        let Some((source, slot)) = tab_move(
            self.tabs.iter().map(|tab| tab.id),
            self.tabs.len(),
            id,
            before,
        ) else {
            return;
        };
        let active = self.tabs[self.selected].id;
        let tab = self.tabs.remove(source);
        self.tabs.insert(slot, tab);
        self.selected = self
            .tabs
            .iter()
            .position(|tab| tab.id == active)
            .expect("selected tab");
    }
}
