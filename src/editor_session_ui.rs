use super::*;
use rustgit_client::editor_session::{self, Group, Layout, Source, View};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub(super) struct Session {
    pub(super) files: BTreeMap<u64, Source>,
    pub(super) views: HashMap<u64, View>,
    pub(super) waiting_primary: Option<u64>,
    markdown: HashMap<u64, u8>,
    errors: HashMap<u64, String>,
    read: Option<Task<()>>,
    file_read: Option<Task<()>>,
}

impl Session {
    pub(super) fn forget(&mut self, id: u64) {
        self.files.remove(&id);
        self.views.remove(&id);
        self.errors.remove(&id);
        self.markdown.remove(&id);
    }
}

pub(super) fn title(source: &Source) -> String {
    let path = source.path();
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    match source {
        Source::Working(_) => name.into_owned(),
        Source::Revision { revision, .. } => format!("{name} ({})", &revision[..8]),
    }
}

enum LoadedText {
    Working(Loaded),
    Revision(String),
}

impl Client {
    pub(in crate::ui) fn restore_editor_session(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.repo.as_ref().map(|repo| repo.root.clone()) else {
            return;
        };
        let epoch = self.epochs[Kind::ProjectFile as usize];
        let task = cx
            .background_executor()
            .spawn(async move { editor_session::load(&project) });
        self.editors.session.read = Some(cx.spawn(async move |owner, cx| {
            let layout = task.await;
            let _ = owner.update(cx, |client, cx| {
                client.editors.session.read.take();
                if let Some(layout) = layout
                    && client.editors.order == [0]
                    && client.epochs[Kind::ProjectFile as usize] == epoch
                {
                    client.install_editor_session(layout, cx);
                }
            });
        }));
    }

    fn install_editor_session(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.editors.next_id = layout.files.keys().next_back().copied().unwrap_or(0) + 1;
        self.editors.recent_tabs = layout.recent_tabs;
        self.editors.session.files = layout.files;
        if let Some(id) = layout.images.keys().next().copied() {
            self.editors.next_preview_id = id - 1;
        }
        self.editors.file_previews = layout
            .images
            .into_iter()
            .map(|(id, path)| FilePreviewTab {
                id,
                path,
                revision: None,
            })
            .collect();
        self.editors.order.clear();
        for tab in layout.primary.tabs {
            self.editors.order.push(tab.id);
            if tab.pinned {
                self.editors.pinned.insert(tab.id);
            }
            if self.editors.session.files.contains_key(&tab.id) {
                self.editors.session.views.insert(tab.id, tab.view);
                if tab.markdown != 0 {
                    self.editors.session.markdown.insert(tab.id, tab.markdown);
                }
            }
        }
        if !self.editors.order.contains(&0) {
            self.editors.order.insert(0, 0);
        }
        self.editors.order.sort_by_key(|id| {
            if *id == 0 {
                0
            } else if self.editors.pinned.contains(id) {
                1
            } else {
                2
            }
        });
        self.editors
            .tab_scroll
            .set_offset(point(px(layout.primary.scroll.min(0.)), px(0.)));
        self.install_session_groups(layout.tree, layout.groups, layout.windows);
        self.activate_editor_tab_inner(layout.primary.selected, cx);
        self.trim_all_editor_tabs(cx);
        if self.watch_diagnostics {
            rustgit_client::diagnostic!(
                "EDITOR_SESSION restored files={} order={:?} images={}",
                self.editors.session.files.len(),
                self.editors.order,
                self.editors.file_previews.len()
            );
        }
        cx.notify();
    }

    pub(in crate::ui) fn flush_editor_session(&self, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.as_ref() else {
            return;
        };
        if self.editors.session.read.is_some() && self.editors.order == [0] {
            return;
        }
        let (tree, groups, windows) = self.session_groups(cx);
        let images: BTreeMap<_, _> = self
            .editors
            .file_previews
            .iter()
            .filter(|tab| tab.revision.is_none())
            .map(|tab| (tab.id, tab.path.clone()))
            .collect();
        let mut primary = Group {
            scroll: f32::from(self.editors.tab_scroll.offset().x),
            ..Group::default()
        };
        let mut files = BTreeMap::new();
        for id in self.editors.order.iter().copied().chain(
            groups
                .values()
                .flat_map(|group| group.tabs.iter().map(|tab| tab.id)),
        ) {
            if files.contains_key(&id) {
                continue;
            }
            let source = self
                .editors
                .session
                .files
                .get(&id)
                .cloned()
                .or_else(|| {
                    self.editors
                        .tabs
                        .iter()
                        .find(|tab| tab.id == id)
                        .map(|tab| Source::Working(tab.version.path.clone()))
                })
                .or_else(|| {
                    self.editors
                        .revision_tabs
                        .iter()
                        .find(|tab| tab.id == id)
                        .map(|tab| Source::Revision {
                            path: tab.path.clone(),
                            revision: tab.revision.clone(),
                            entry: tab.source.clone(),
                        })
                });
            if let Some(source) = source {
                files.insert(id, source);
            }
        }
        for &id in &self.editors.order {
            if id != 0 && !files.contains_key(&id) && !images.contains_key(&id) {
                continue;
            }
            let view = self
                .editors
                .session
                .views
                .get(&id)
                .copied()
                .or_else(|| {
                    self.editors
                        .tabs
                        .iter()
                        .find(|tab| tab.id == id)
                        .map(|tab| tab.editor.read(cx).session_view())
                })
                .or_else(|| {
                    self.editors
                        .revision_tabs
                        .iter()
                        .find(|tab| tab.id == id)
                        .map(|tab| tab.editor.read(cx).session_view())
                })
                .unwrap_or_default();
            primary.tabs.push(editor_session::Tab {
                id,
                view,
                pinned: self.editors.pinned.contains(&id),
                markdown: self
                    .editors
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .map_or_else(
                        || self.editors.session.markdown.get(&id).copied().unwrap_or(0),
                        |tab| match tab.markdown {
                            markdown_ui::Mode::Source => 0,
                            markdown_ui::Mode::Split => 1,
                            markdown_ui::Mode::Preview => 2,
                        },
                    ),
            });
            if self.editor_active(id) {
                primary.selected = id;
            }
        }
        let recent_tabs = self
            .editors
            .recent_tabs
            .iter()
            .copied()
            .filter(|id| files.contains_key(id) || images.contains_key(id))
            .collect();
        if let Err(error) = editor_session::save(
            &repo.root,
            Layout {
                primary,
                groups,
                tree,
                files,
                recent_tabs,
                images,
                windows,
            },
        ) {
            log::warn!("Could not save the editor layout: {error}");
        }
    }

    pub(super) fn activate_session_working(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let id = self.session_working_id(path);
        id.is_some_and(|id| self.activate_session_tab(id, cx))
    }

    pub(super) fn session_working_id(&self, path: &Path) -> Option<u64> {
        self.editors.session.files.iter().find_map(|(&id, source)| {
            matches!(source,Source::Working(saved) if saved==path).then_some(id)
        })
    }

    pub(super) fn activate_session_revision(
        &mut self,
        revision: &str,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> bool {
        let id=self.editors.session.files.iter().find_map(|(&id,source)|matches!(source,Source::Revision{path:saved,revision:commit,..} if saved==path && commit==revision).then_some(id));
        id.is_some_and(|id| self.activate_session_tab(id, cx))
    }

    fn activate_session_tab(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if self.focus_open_group_tab(id, cx) {
            return true;
        }
        if self.editors.order.contains(&id) {
            self.activate_editor_tab(id, cx);
            return true;
        }
        false
    }

    pub(super) fn prepare_editor_session(&mut self, cx: &mut Context<Self>) {
        if self.editors.session.files.is_empty()
            || self.editors.session.file_read.is_some()
            || self.editors.pending.is_some()
        {
            return;
        }
        let id = self
            .editors
            .session
            .waiting_primary
            .into_iter()
            .chain(self.visible_session_files())
            .find(|id| {
                self.editors.session.files.contains_key(id)
                    && !self.editors.session.errors.contains_key(id)
            });
        let Some(id) = id else {
            return;
        };
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let source = self.editors.session.files[&id].clone();
        let task = cx.background_executor().spawn(async move {
            match source {
                Source::Working(path) => repo.editor_file(&path).map(LoadedText::Working),
                Source::Revision { entry, .. } => {
                    repo.revision_text(&entry).map(LoadedText::Revision)
                }
            }
        });
        self.editors.session.file_read = Some(cx.spawn(async move |owner, cx| {
            let result = task.await;
            let _ = owner.update(cx, |client, cx| {
                client.editors.session.file_read.take();
                client.receive_session_file(id, result, cx);
                cx.notify();
            });
        }));
    }

    fn receive_session_file(
        &mut self,
        id: u64,
        result: Result<LoadedText, rustgit_client::git::GitError>,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.editors.session.files.get(&id).cloned() else {
            return;
        };
        if self.editors.session.waiting_primary != Some(id)
            && !self.visible_session_files().any(|file| file == id)
        {
            return;
        }
        let result = result.map_err(|error| error.to_string()).and_then(|text| {
            let bytes = match &text {
                LoadedText::Working(file) => file.text.len(),
                LoadedText::Revision(text) => text.len(),
            };
            self.editors
                .budget
                .reserve(bytes)
                .filter(|_| self.editors.tabs.len() + self.editors.revision_tabs.len() < 32)
                .map(|lease| (text, lease))
                .ok_or_else(|| String::from("Close file tabs to free space, then try again."))
        });
        let (loaded, lease) = match result {
            Ok(loaded) => loaded,
            Err(error) => {
                self.editors.session.errors.insert(id, error);
                return;
            }
        };
        match (loaded, source) {
            (LoadedText::Working(file), Source::Working(_)) => {
                self.insert_file_editor(id, file, lease, false, cx);
            }
            (
                LoadedText::Revision(text),
                Source::Revision {
                    path,
                    revision,
                    entry,
                },
            ) => {
                let editor = cx.new(|cx| {
                    Editor::file(text, true, cx)
                        .with_file_syntax(&path)
                        .with_line_numbers()
                        .with_budget(lease)
                        .with_history_budget(&self.editors.history_budget)
                });
                self.editors.revision_tabs.push(RevisionTab {
                    id,
                    path,
                    revision,
                    source: entry,
                    editor,
                });
            }
            _ => return,
        }
        self.finish_session_file(id, cx);
        if self.editors.session.waiting_primary == Some(id) {
            self.activate_editor_tab_inner(id, cx);
        }
    }

    pub(super) fn finish_session_file(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.editors.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.markdown = match self.editors.session.markdown.get(&id) {
                Some(1) => markdown_ui::Mode::Split,
                Some(2) => markdown_ui::Mode::Preview,
                _ => markdown_ui::Mode::Source,
            };
        }
        if let Some(view) = self.editors.session.views.get(&id).copied()
            && let Some(editor) = self
                .editors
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
        {
            editor.update(cx, |editor, _| editor.restore_session_view(view));
        }
        if self.watch_diagnostics {
            rustgit_client::diagnostic!("EDITOR_SESSION loaded id={id}");
        }
        self.editors.session.forget(id);
    }

    pub(in crate::ui) fn primary_session_content(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.editors
            .session
            .waiting_primary
            .map(|id| self.session_loading(id, cx))
    }

    pub(in crate::ui) fn primary_session_pending(&self) -> bool {
        self.editors.session.waiting_primary.is_some()
    }

    pub(super) fn session_loading(&self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let error = self.editors.session.errors.get(&id);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_color(rgb(MUTED))
            .child(error.cloned().unwrap_or_else(|| "Loading file…".into()))
            .when(error.is_some(), |view| {
                view.child(
                    button("Retry").on_click(cx.listener(move |client, _, _, cx| {
                        client.editors.session.errors.remove(&id);
                        cx.notify();
                    })),
                )
            })
            .into_any_element()
    }
}
