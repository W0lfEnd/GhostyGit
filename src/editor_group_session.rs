use super::*;
use rustgit_client::editor_session::{DetachedWindow, Group, Tab, Tree};

impl Node {
    fn session_node(&self) -> Tree {
        match self {
            Node::Pane(PRIMARY) => Tree::Primary,
            Node::Pane(id) => Tree::Group(*id),
            Node::Split {
                id,
                down,
                fraction,
                first,
                second,
            } => Tree::Split {
                id: *id,
                down: *down,
                fraction: *fraction,
                first: Box::new(first.session_node()),
                second: Box::new(second.session_node()),
            },
        }
    }

    fn from_session(tree: Tree, next: &mut u64) -> Self {
        match tree {
            Tree::Primary => Self::Pane(PRIMARY),
            Tree::Group(id) => Self::Pane(id),
            Tree::Split {
                id,
                down,
                fraction,
                first,
                second,
            } => {
                *next = (*next).max(id);
                Self::Split {
                    id,
                    down,
                    fraction,
                    first: Box::new(Self::from_session(*first, next)),
                    second: Box::new(Self::from_session(*second, next)),
                }
            }
        }
    }
}

impl Client {
    pub(in crate::ui::editor_ui) fn apply_tab_preferences(
        &mut self,
        preferences: TabPreferences,
        cx: &mut Context<Self>,
    ) {
        let row_changed = self.editors.tab_preferences.pinned_row != preferences.pinned_row
            || self.editors.tab_preferences.placement != preferences.placement;
        let limit_changed = self.editors.tab_preferences.tab_limit != preferences.tab_limit
            || self.editors.tab_preferences.overflow != preferences.overflow;
        self.editors.tab_preferences = preferences;
        if limit_changed {
            self.trim_all_editor_tabs(cx);
        }
        if row_changed {
            self.editors.tab_scroll.set_offset(point(px(0.), px(0.)));
            if let Some(id) = self
                .editors
                .order
                .iter()
                .copied()
                .find(|&id| self.editor_active(id))
            {
                self.reveal_tab(PRIMARY, id);
            }
            for (&group, pane) in &self.editors.groups.panes {
                pane.scroll.set_offset(point(px(0.), px(0.)));
                self.reveal_tab(group, pane.tabs[pane.selected].id);
            }
        }
    }

    pub(in crate::ui::editor_ui) fn session_groups(
        &self,
        cx: &mut Context<Self>,
    ) -> (Tree, BTreeMap<u64, Group>, BTreeMap<u64, DetachedWindow>) {
        let groups = self
            .editors
            .groups
            .panes
            .iter()
            .map(|(&id, pane)| {
                let tabs = pane
                    .tabs
                    .iter()
                    .map(|tab| Tab {
                        id: tab.id,
                        pinned: tab.pinned,
                        markdown: 0,
                        view: tab
                            .view
                            .as_ref()
                            .map_or(tab.saved_view, |view| view.read(cx).session_view()),
                    })
                    .collect();
                (
                    id,
                    Group {
                        tabs,
                        selected: pane.tabs[pane.selected].id,
                        scroll: f32::from(pane.scroll.offset().x),
                        window: None,
                    },
                )
            })
            .collect();
        let windows = self
            .editors
            .groups
            .windows
            .iter()
            .map(|(&id, detached)| {
                let (bounds, active) = detached
                    .handle
                    .and_then(|handle| {
                        handle
                            .update(cx, |_, window, cx| {
                                let bounds = match window.window_bounds() {
                                    WindowBounds::Windowed(bounds)
                                    | WindowBounds::Maximized(bounds)
                                    | WindowBounds::Fullscreen(bounds) => bounds,
                                };
                                let active = self
                                    .focused_group(window, cx)
                                    .map_or(detached.active, |(group, _)| group);
                                (editor_windows_ui::window_geometry(bounds), active)
                            })
                            .ok()
                    })
                    .unwrap_or((detached.bounds, detached.active));
                (
                    id,
                    DetachedWindow {
                        bounds,
                        active,
                        tree: detached.tree.session_node(),
                    },
                )
            })
            .collect();
        (self.editors.groups.tree.session_node(), groups, windows)
    }

    pub(in crate::ui::editor_ui) fn install_session_groups(
        &mut self,
        tree: Tree,
        groups: BTreeMap<u64, Group>,
        mut windows: BTreeMap<u64, DetachedWindow>,
    ) {
        let model = &mut self.editors.groups;
        model.tree = Node::from_session(tree, &mut model.next_id);
        for (id, mut group) in groups {
            model.next_id = model.next_id.max(id);
            let scroll = ScrollHandle::new();
            scroll.set_offset(point(px(group.scroll.min(0.)), px(0.)));
            group.tabs.sort_by_key(|tab| !tab.pinned);
            let selected = group
                .tabs
                .iter()
                .position(|tab| tab.id == group.selected)
                .unwrap_or(0);
            let tabs = group
                .tabs
                .into_iter()
                .map(|tab| GroupTab {
                    id: tab.id,
                    pinned: tab.pinned,
                    saved_view: tab.view,
                    view: None,
                    _limit: None,
                })
                .collect();
            model.panes.insert(
                id,
                Pane {
                    tabs,
                    selected,
                    scroll,
                    floating: None,
                },
            );
            if let Some(bounds) = group.window {
                windows.insert(
                    id,
                    DetachedWindow {
                        bounds,
                        tree: Tree::Group(id),
                        active: id,
                    },
                );
            }
        }
        let mut leaves = Vec::new();
        for (id, window) in windows {
            model.next_id = model.next_id.max(id);
            let tree = Node::from_session(window.tree, &mut model.next_id);
            tree.leaves(&mut leaves);
            for group in leaves.drain(..) {
                model
                    .panes
                    .get_mut(&group)
                    .expect("validated detached pane")
                    .floating = Some(id);
            }
            model.windows.insert(
                id,
                Detached {
                    tree,
                    active: window.active,
                    bounds: window.bounds,
                    handle: None,
                    opening: false,
                },
            );
        }
    }

    pub(in crate::ui::editor_ui) fn visible_session_files(&self) -> impl Iterator<Item = u64> + '_ {
        self.editors
            .groups
            .panes
            .values()
            .map(|pane| pane.tabs[pane.selected].id)
    }

    pub(super) fn materialize_selected_group_views(
        &mut self,
        detached: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let pending: Vec<_> = self
            .editors
            .groups
            .panes
            .iter()
            .filter(|(_, pane)| pane.floating == detached)
            .filter_map(|(&group, pane)| {
                let tab = &pane.tabs[pane.selected];
                (tab.view.is_none() && self.source_editor(tab.id).is_some())
                    .then_some((group, tab.id))
            })
            .collect();
        for (group, id) in pending {
            if let Some(tab) = self.linked_tab(TabTarget::Group(group, id), cx)
                && let Some(pane) = self.editors.groups.panes.get_mut(&group)
            {
                pane.tabs[pane.selected] = tab;
            }
        }
    }

    pub(in crate::ui::editor_ui) fn restore_session_windows(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let parent = crate::modal::native_handle(window);
        let windows: Vec<_> = self
            .editors
            .groups
            .windows
            .iter()
            .filter(|(_, window)| !window.opening && window.handle.is_none())
            .map(|(&id, window)| (id, window.bounds))
            .collect();
        for (id, [x, y, width, height]) in windows {
            let bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
            let geometry = cx
                .displays()
                .iter()
                .map(|display| display.bounds())
                .find(|display| display.contains(&bounds.origin))
                .map_or_else(
                    || Bounds::centered(None, size(px(920.), px(640.)), cx),
                    |display| {
                        let width = bounds
                            .size
                            .width
                            .clamp(px(440.), display.size.width.max(px(440.)));
                        let height = bounds
                            .size
                            .height
                            .clamp(px(340.), display.size.height.max(px(340.)));
                        Bounds::new(
                            point(
                                clamp_position(
                                    bounds.origin.x,
                                    display.left(),
                                    display.right() - width,
                                ),
                                clamp_position(
                                    bounds.origin.y,
                                    display.top(),
                                    display.bottom() - height,
                                ),
                            ),
                            size(width, height),
                        )
                    },
                );
            self.spawn_floating_window(id, geometry, parent, None, cx);
        }
    }
}

fn clamp_position(value: Pixels, min: Pixels, max: Pixels) -> Pixels {
    value.clamp(min, max.max(min))
}
