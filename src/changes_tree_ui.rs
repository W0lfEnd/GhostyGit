use super::*;

impl Client {
    pub(super) fn append_change_tree(&mut self, untracked: bool) {
        let files: std::collections::HashMap<_, _> = self
            .snapshot
            .changes
            .iter()
            .enumerate()
            .filter(|(_, change)| change.untracked() == untracked)
            .map(|(index, change)| (change.path.as_path(), index))
            .collect();
        for entry in rustgit_client::tree::rows_from(
            files.keys().copied(),
            &self.change_collapsed[usize::from(untracked)],
        ) {
            if entry.folder {
                self.change_folders
                    .insert(self.change_rows.len(), (entry, untracked));
                self.change_rows.push(None);
            } else {
                self.change_rows
                    .push(files.get(entry.path.as_path()).copied());
            }
        }
    }

    pub(super) fn change_depth(&self, row: usize) -> usize {
        let Some(index) = self.change_rows[row] else {
            return 0;
        };
        self.change_folders
            .range(..row)
            .rev()
            .find(|(_, (folder, untracked))| {
                *untracked == self.snapshot.changes[index].untracked()
                    && self.snapshot.changes[index].path.starts_with(&folder.path)
            })
            .map_or(0, |(_, (folder, _))| folder.depth + 1)
    }

    fn toggle_change_folder(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some((folder, untracked)) = self.change_folders.get(&row) {
            let path = folder.path.clone();
            let collapsed = &mut self.change_collapsed[usize::from(*untracked)];
            if !collapsed.remove(&path) {
                collapsed.insert(path);
            }
            self.rebuild_changes();
            cx.notify();
        }
    }

    pub(super) fn navigate_change_tree(&mut self, expand: bool, cx: &mut Context<Self>) {
        let Some(row) = self.change_cursor_row() else {
            return;
        };
        let key = self.change_key(row);
        let open = match &key {
            ChangeKey::Group(untracked) => Some(if *untracked {
                self.untracked_expanded
            } else {
                self.tracked_expanded
            }),
            ChangeKey::Directory(path, untracked) => {
                Some(!self.change_collapsed[usize::from(*untracked)].contains(path))
            }
            ChangeKey::File(_) => None,
        };
        if open.is_some_and(|open| open != expand) {
            match key {
                ChangeKey::Group(untracked) => {
                    if untracked {
                        self.untracked_expanded = expand;
                    } else {
                        self.tracked_expanded = expand;
                    }
                    self.rebuild_changes();
                }
                ChangeKey::Directory(..) => self.toggle_change_folder(row, cx),
                _ => {}
            }
        } else if expand
            && open == Some(true)
            && row + 1 < self.change_rows.len()
            && self.untracked_group_row != Some(row + 1)
        {
            self.choose_change(row + 1, false, false, cx);
            if self.working_diff.is_some() {
                self.show_working_diff(cx);
            }
        } else if !expand {
            let (path, untracked) = match &key {
                ChangeKey::Directory(path, untracked) => (path, *untracked),
                ChangeKey::File(path) => (
                    path,
                    self.snapshot.changes[self.change_rows[row].expect("file row")].untracked(),
                ),
                ChangeKey::Group(_) => return,
            };
            let parent = self
                .change_folders
                .range(..row)
                .rev()
                .find(|(_, (folder, group))| *group == untracked && path.starts_with(&folder.path))
                .map_or_else(
                    || {
                        if untracked {
                            self.untracked_group_row.unwrap_or(0)
                        } else {
                            0
                        }
                    },
                    |(index, _)| *index,
                );
            self.choose_change(parent, false, false, cx);
        }
        if let Some(row) = self.change_cursor_row() {
            self.changes_scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
        cx.notify();
    }

    pub(super) fn change_folder_row(
        &self,
        row: usize,
        selected: bool,
        color: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (folder, untracked) = &self.change_folders[&row];
        let key = self.change_key(row);
        let mut count = 0;
        let mut checked = 0;
        for change in &self.snapshot.changes {
            if key.contains(change) {
                count += 1;
                checked += usize::from(self.checked.contains(&change.path));
            }
        }
        let expanded = !self.change_collapsed[usize::from(*untracked)].contains(&folder.path);
        div()
            .id(("change-folder", row))
            .h(px(24.))
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(18. + folder.depth as f32 * 18.))
            .rounded(px(4.))
            .when(selected, |view| view.bg(rgb(color)))
            .child(
                div()
                    .id(("change-folder-expand", row))
                    .child(icon(if expanded { "down" } else { "right" }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.changes_focus);
                        this.choose_change(row, false, false, cx);
                        this.toggle_change_folder(row, cx);
                    })),
            )
            .child(
                div()
                    .id(("change-folder-check", row))
                    .child(inclusion_checkbox(if checked == count {
                        2
                    } else if checked > 0 {
                        1
                    } else {
                        0
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.changes_focus);
                        this.choose_change(row, false, false, cx);
                        this.toggle_inclusion(&ToggleInclusion, window, cx);
                    })),
            )
            .child(icon("folder"))
            .child(folder.label.clone())
            .child(div().text_color(rgb(MUTED)).child(file_count(count)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.changes_focus);
                let modifiers = event.modifiers();
                this.choose_change(row, modifiers.shift, modifiers.control, cx);
                if event.click_count() == 2 {
                    this.toggle_change_folder(row, cx);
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
    }

    fn apply_change_grouping(
        &mut self,
        grouped: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_grouped = grouped;
        self.change_group_menu = None;
        if !grouped {
            self.change_selection
                .retain(|key| !matches!(key, ChangeKey::Directory(..)));
        }
        if let Err(error) = rustgit_client::changes::save_directory_grouping(grouped) {
            rustgit_client::diagnostic!("Changes grouping: {error}");
        }
        self.rebuild_changes();
        window.focus(&self.changes_focus);
        cx.notify();
    }

    pub(super) fn change_grouping_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let position = self.change_group_menu.expect("open grouping menu");
        div()
            .id("change-grouping-menu")
            .track_focus(&self.changes_menu_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "up" | "down" => {
                        this.change_group_cursor = !this.change_group_cursor;
                    }
                    "home" => this.change_group_cursor = false,
                    "end" => this.change_group_cursor = true,
                    "enter" | "space" => {
                        this.apply_change_grouping(this.change_group_cursor, window, cx)
                    }
                    "escape" => {
                        this.change_group_menu = None;
                        window.focus(&this.changes_focus);
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .absolute()
            .left(position.x)
            .top(position.y)
            .w(px(190.))
            .p(px(5.))
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(7.))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.change_group_menu = None;
                cx.notify();
            }))
            .child(
                div()
                    .px(px(8.))
                    .py(px(5.))
                    .text_color(rgb(MUTED))
                    .child("Group By"),
            )
            .children([false, true].into_iter().map(|grouped| {
                div()
                    .id(("change-grouping", usize::from(grouped)))
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(4.))
                    .when(self.change_group_cursor == grouped, |view| {
                        view.bg(rgb(SELECTED))
                    })
                    .hover(|view| view.bg(rgb(SELECTED)))
                    .child(checkbox(self.change_grouped == grouped))
                    .child(if grouped { "Directory" } else { "None" })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_change_grouping(grouped, window, cx);
                    }))
            }))
            .into_any_element()
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn change_tree_arrows_follow_folders_without_affecting_other_groups(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, cx| {
                client.snapshot.changes = [
                    ("src/a.rs", false),
                    ("src/nested/b.rs", false),
                    ("src/new.rs", true),
                ]
                .map(|(path, untracked)| rustgit_client::git::Change {
                    path: path.into(),
                    original_path: None,
                    index: if untracked { b'?' } else { b' ' },
                    worktree: if untracked { b'?' } else { b'M' },
                })
                .into();
                client.change_grouped = true;
                client.tracked_expanded = true;
                client.untracked_expanded = true;
                client.rebuild_changes();
                client.choose_change(1, false, false, cx);
                let key = client.change_key(1);
                assert_eq!(key, ChangeKey::Directory("src".into(), false));
                client.navigate_change_tree(false, cx);
                assert_eq!(client.change_selection.cursor.as_ref(), Some(&key));
                assert_eq!(client.change_rows.len(), 5);
                assert_eq!(
                    client
                        .change_selection
                        .changes(&client.snapshot.changes)
                        .count(),
                    2
                );
                client.navigate_change_tree(true, cx);
                client.navigate_change_tree(true, cx);
                assert_eq!(
                    client.change_selection.cursor,
                    Some(ChangeKey::Directory("src/nested".into(), false))
                );
                client.navigate_change_tree(false, cx);
                client.navigate_change_tree(false, cx);
                assert_eq!(client.change_selection.cursor, Some(key));
                assert!(client.change_collapsed[1].is_empty());
            })
            .unwrap();
    }
}
