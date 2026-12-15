use super::*;
use rustgit_client::editor_tab_settings::Overflow;

fn counts_toward_tab_limit(id: u64) -> bool {
    !matches!(id, 0 | COMMIT_PREVIEW_TAB | WORKING_PREVIEW_TAB)
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn automatic_close_uses_pane_history_without_closing_pinned_or_selected_tabs(
        cx: &mut TestAppContext,
    ) {
        let window = cx.add_window(|window, cx| Client::new(None, window, cx));
        window
            .update(cx, |client, _, cx| {
                client.editors.tab_preferences.tab_limit = 2;
                client.editors.recent_tabs = vec![3, 1, 2, 4, 9];
                client.editors.groups.panes.insert(
                    1,
                    Pane {
                        tabs: (1..=4)
                            .map(|id| GroupTab {
                                id,
                                pinned: id == 1,
                                view: None,
                                saved_view: Default::default(),
                                _limit: None,
                            })
                            .collect(),
                        selected: 3,
                        scroll: ScrollHandle::new(),
                        floating: None,
                    },
                );
                let ids = client.editors.groups.ids(1);
                assert_eq!(client.auto_close_order(1, 4, ids), [3, 2]);
                client.trim_all_editor_tabs(cx);
                assert_eq!(client.editors.groups.ids(1).collect::<Vec<_>>(), [1, 4]);
                assert!(client.group_tab_selected(1, 4));
                assert_eq!(client.editors.recent_tabs, [1, 4, 9]);
                client.editors.tab_preferences.tab_limit = 1;
                client.trim_all_editor_tabs(cx);
                assert_eq!(client.editors.groups.ids(1).collect::<Vec<_>>(), [1, 4]);
            })
            .unwrap();
    }
}

impl Client {
    pub(in crate::ui::editor_ui) fn trim_all_editor_tabs(&mut self, cx: &mut Context<Self>) {
        let active = self
            .editors
            .order
            .iter()
            .copied()
            .find(|&id| self.editor_active(id))
            .unwrap_or(0);
        self.trim_editor_tabs(PRIMARY, active, cx);
        let limit = usize::from(self.editors.tab_preferences.tab_limit);
        let oversize: Vec<_> = self
            .editors
            .groups
            .panes
            .iter()
            .filter(|(_, pane)| pane.tabs.len() > limit)
            .map(|(&group, pane)| (group, pane.tabs[pane.selected].id))
            .collect();
        for (group, active) in oversize {
            self.trim_editor_tabs(group, active, cx);
        }
    }

    pub(in crate::ui::editor_ui) fn trim_editor_tabs(
        &mut self,
        group: u64,
        keep: u64,
        cx: &mut Context<Self>,
    ) {
        if self.editors.pending.is_some() || self.has_editor_conflict() {
            return;
        }
        let candidates = if group == PRIMARY {
            self.auto_close_order(
                group,
                keep,
                self.editors
                    .order
                    .iter()
                    .copied()
                    .filter(|&id| counts_toward_tab_limit(id)),
            )
        } else {
            self.auto_close_order(group, keep, self.editors.groups.ids(group))
        };
        for id in candidates {
            if group == PRIMARY {
                self.close_editor_tab(id, cx);
            } else {
                self.close_group_tab_model(group, id, cx);
            }
            // Closed drafts still belong to the save queue. Clean documents can be read on demand.
            if self.editors.closed.contains(&id)
                && self.editors.saving != Some(id)
                && self.editors.working_editor != Some(id)
                && self
                    .editors
                    .tabs
                    .iter()
                    .any(|tab| tab.id == id && !tab.dirty)
            {
                self.remove_editor_tab(id, cx);
            }
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "EDITOR_LIMIT closed group={group} id={id} keep={keep}"
                );
            }
        }
    }

    fn auto_close_order(
        &self,
        group: u64,
        keep: u64,
        tabs: impl Iterator<Item = u64> + Clone,
    ) -> Vec<u64> {
        let over = tabs
            .clone()
            .count()
            .saturating_sub(usize::from(self.editors.tab_preferences.tab_limit));
        if over == 0 {
            return Vec::new();
        }
        let eligible = tabs.enumerate().filter_map(|(index, id)| {
            let target = tab_target(group, id);
            (id != keep && !self.tab_pinned(target)).then_some((index, id, target))
        });
        let unchanged = (self.editors.tab_preferences.overflow == Overflow::Unchanged)
            .then(|| self.unchanged_tab_paths(eligible.clone().map(|(_, _, target)| target)));
        let mut ordered: Vec<_> = eligible
            .map(|(index, id, target)| {
                let visit = self
                    .editors
                    .recent_tabs
                    .iter()
                    .position(|&visited| visited == id);
                let changed = unchanged.as_ref().is_some_and(|paths| {
                    self.editors
                        .tabs
                        .iter()
                        .any(|tab| tab.id == id && tab.dirty)
                        || self
                            .working_tab_path(target)
                            .is_some_and(|path| !paths.contains(path))
                });
                // The reference starts with tabs outside the history, then partitions visited tabs by status.
                (
                    (
                        visit.is_some(),
                        visit.is_some() && changed,
                        visit.unwrap_or(index),
                        index,
                    ),
                    id,
                )
            })
            .collect();
        ordered.sort_unstable_by_key(|&(key, _)| key);
        ordered.into_iter().take(over).map(|(_, id)| id).collect()
    }
}
