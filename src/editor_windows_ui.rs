use super::*;

pub(super) struct EditorWindow {
    owner: WeakEntity<Client>,
    id: u64,
    needs_initial_focus: bool,
    _owner: Subscription,
    _ownership: crate::modal::Ownership,
}

impl Client {
    pub(in crate::ui::editor_ui) fn open_tab_in_new_window(
        &mut self,
        target: TabTarget,
        move_tab: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.can_split_tab(target) {
            return;
        }
        let Some(id) = target.file_id() else {
            return;
        };
        if let Some((&group, pane)) =
            self.editors.groups.panes.iter_mut().find(|(_, pane)| {
                pane.floating.is_some() && pane.tabs.iter().any(|tab| tab.id == id)
            })
        {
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
            if move_tab && group != target.group() {
                self.remove_from_group(target.group(), id, cx);
            }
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
            cx.notify();
            return;
        }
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
        let group = self.editors.groups.next_id + 1;
        self.editors.groups.next_id = group;
        self.editors.groups.panes.insert(
            group,
            Pane {
                tabs: vec![tab],
                selected: 0,
                scroll: ScrollHandle::new(),
                floating: Some(group),
            },
        );
        let parent = self.editors.groups.drag_routes.main_native_handle();
        let bounds = Bounds::centered(None, size(px(920.), px(640.)), cx);
        self.editors.groups.windows.insert(
            group,
            Detached {
                tree: Node::Pane(group),
                active: group,
                bounds: window_geometry(bounds),
                handle: None,
                opening: false,
            },
        );
        self.note_tab_visit(id);
        self.spawn_floating_window(group, bounds, parent, move_tab.then_some(target), cx);
    }

    pub(super) fn spawn_floating_window(
        &mut self,
        window_id: u64,
        bounds: Bounds<Pixels>,
        parent: isize,
        source: Option<TabTarget>,
        cx: &mut Context<Self>,
    ) {
        let Some(detached) = self.editors.groups.windows.get_mut(&window_id) else {
            return;
        };
        if detached.opening || detached.handle.is_some() {
            return;
        }
        detached.opening = true;
        detached.bounds = window_geometry(bounds);
        let group = detached.active;
        let pane = &self.editors.groups.panes[&group];
        let tab = &pane.tabs[pane.selected];
        let id = tab.id;
        let focus = tab
            .view
            .as_ref()
            .map(|editor| editor.read(cx).focus.clone());
        let title = self
            .tab_path(TabTarget::Group(group, id))
            .and_then(Path::file_name)
            .map_or_else(
                || "Editor".into(),
                |name| name.to_string_lossy().into_owned(),
            );
        let owner = cx.weak_entity();
        cx.defer(move |cx| {
            let Some(owner) = owner.upgrade() else {
                return;
            };
            if !owner
                .read(cx)
                .editors
                .groups
                .windows
                .contains_key(&window_id)
            {
                return;
            }
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(440.), px(340.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(title.into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    if let Some(focus) = focus {
                        window.focus(&focus);
                    }
                    cx.new(|cx| EditorWindow::new(owner.clone(), window_id, parent, window, cx))
                },
            );
            owner.update(cx, |owner, cx| {
                match opened {
                    Ok(handle) => {
                        let Some(detached) = owner.editors.groups.windows.get_mut(&window_id)
                        else {
                            cx.defer(move |cx| {
                                let _ = handle.update(cx, |_, window, _| window.remove_window());
                            });
                            return;
                        };
                        detached.handle = Some(handle);
                        detached.opening = false;
                        if let Some(target) = source {
                            owner.remove_from_group(target.group(), id, cx);
                        }
                        if owner.watch_diagnostics {
                            rustgit_client::diagnostic!(
                                "EDITOR_WINDOW group={group} id={id} moved={}",
                                source.is_some()
                            );
                        }
                    }
                    Err(error) => {
                        owner.recover_failed_detached_window(window_id);
                        owner.report_push_error(
                            format!("Cannot open the editor window: {error}"),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        });
    }

    fn recover_failed_detached_window(&mut self, id: u64) {
        let Some(window) = self.editors.groups.windows.remove(&id) else {
            return;
        };
        let mut groups = Vec::new();
        window.tree.leaves(&mut groups);
        for group in groups {
            self.editors.groups.drag_routes.remove(group);
            let Some(pane) = self.editors.groups.panes.remove(&group) else {
                continue;
            };
            for tab in pane.tabs {
                if !self.editors.order.contains(&tab.id)
                    && !self.editors.groups.contains_tab(tab.id)
                {
                    self.editors.order.push(tab.id);
                    self.editors.session.views.insert(tab.id, tab.saved_view);
                    if tab.pinned {
                        self.editors.pinned.insert(tab.id);
                    }
                }
            }
        }
    }

    fn can_close_floating_window(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.editors.pending.is_some() || self.has_editor_conflict() {
            return false;
        }
        let Some(detached) = self.editors.groups.windows.get_mut(&id) else {
            return true;
        };
        detached.handle = None;
        let mut groups = Vec::new();
        detached.tree.leaves(&mut groups);
        for group in groups {
            let pane = &self.editors.groups.panes[&group];
            let selected = pane.tabs[pane.selected].id;
            let ids: Vec<_> = pane
                .tabs
                .iter()
                .map(|tab| tab.id)
                .filter(|&id| id != selected)
                .chain([selected])
                .collect();
            for id in ids {
                self.close_group_tab(group, id, window, cx);
            }
        }
        true
    }

    pub(in crate::ui) fn close_detached_editors(&mut self, cx: &mut Context<Self>) {
        let groups = &mut self.editors.groups;
        let windows = std::mem::take(&mut groups.windows);
        groups.panes.retain(|id, pane| {
            if pane.floating.is_some() {
                groups.drag_routes.remove(*id);
            }
            pane.floating.is_none()
        });
        if !windows.is_empty() {
            cx.defer(move |cx| {
                for handle in windows.into_values().filter_map(|detached| detached.handle) {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
            });
        }
    }
}

pub(super) fn window_geometry(bounds: Bounds<Pixels>) -> [f32; 4] {
    [
        bounds.origin.x.into(),
        bounds.origin.y.into(),
        bounds.size.width.into(),
        bounds.size.height.into(),
    ]
}

impl EditorWindow {
    fn new(
        owner: Entity<Client>,
        id: u64,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = owner.downgrade();
        let close_owner = weak.clone();
        window.on_window_should_close(cx, move |window, cx| {
            close_owner
                .update(cx, |owner, cx| {
                    owner.can_close_floating_window(id, window, cx)
                })
                .unwrap_or(true)
        });
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                let owner = this.owner.clone();
                cx.defer(move |cx| {
                    if !crate::modal::application_is_foreground() {
                        let _ = owner.update(cx, |owner, cx| owner.save_all_editors(true, cx));
                    }
                });
            }
        })
        .detach();
        let subscription = cx.observe(&owner, |_, _, cx| cx.notify());
        Self {
            owner: weak,
            id,
            needs_initial_focus: true,
            _owner: subscription,
            _ownership: crate::modal::Ownership::popup(window, parent),
        }
    }
}

impl Render for EditorWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self
            .owner
            .update(cx, |owner, cx| {
                owner.present_copy_paths(window, cx);
                owner.prepare_group_editors(Some(self.id), window, cx);
                owner.prepare_editor_session(cx);
                let detached = owner.editors.groups.windows.get(&self.id)?;
                let pane = &owner.editors.groups.panes[&detached.active];
                if self.needs_initial_focus
                    && let Some(editor) = &pane.tabs[pane.selected].view
                {
                    self.needs_initial_focus = false;
                    if window.focused(cx).is_none() {
                        window.focus(&editor.read(cx).focus);
                    }
                }
                Some(
                    div()
                        .id("floating-editor")
                        .relative()
                        .size_full()
                        .flex()
                        .bg(rgb(CHROME))
                        .text_color(rgb(TEXT))
                        .font_family("Inter")
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .key_context("GitClient")
                        .on_action(cx.listener(Client::save_editor))
                        .on_action(cx.listener(Client::close_file_action))
                        .on_action(cx.listener(Client::tab_reopen_key))
                        .on_action(cx.listener(|owner, _: &NextTab, window, cx| {
                            owner.cycle_group_tab(1, window, cx);
                        }))
                        .on_action(cx.listener(|owner, _: &PreviousTab, window, cx| {
                            owner.cycle_group_tab(-1, window, cx);
                        }))
                        .on_mouse_move(cx.listener(|owner, event: &MouseMoveEvent, _, cx| {
                            if let Some(Split::EditorGroup(id, down, bounds)) = owner.split {
                                if event.pressed_button == Some(MouseButton::Left) {
                                    owner.resize_editor_group(id, down, bounds, event.position, cx);
                                } else {
                                    owner.split = None;
                                }
                            }
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|owner, _, _, _| {
                                if matches!(owner.split, Some(Split::EditorGroup(..))) {
                                    owner.split = None;
                                }
                            }),
                        )
                        .child(owner.render_editor_node(&detached.tree, &mut None, cx))
                        .child(owner.tab_context_menu(window, cx)),
                )
            })
            .ok()
            .flatten();
        if content.is_none() {
            window.remove_window();
        }
        div().size_full().children(content)
    }
}
