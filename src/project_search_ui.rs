use super::*;
use crate::{
    input::Submitted,
    modal::{Ownership, native_handle},
    search_widgets::{self, SearchOption},
};
use rustgit_client::{
    cancellation::Cancellation,
    project_search::{Edit, FileMatches, Filter, Results},
    text_search::{Matcher, Options},
};

actions!(
    project_search,
    [
        FindFiles,
        ReplaceFiles,
        OpenResult,
        OpenFindWindow,
        CloseSearch,
        ResultsFocus,
        NextResult,
        PreviousResult
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-f", FindFiles, None),
        KeyBinding::new("ctrl-shift-r", ReplaceFiles, None),
        KeyBinding::new("escape", CloseSearch, Some("ProjectFind")),
        KeyBinding::new("ctrl-down", ResultsFocus, Some("ProjectFind")),
        KeyBinding::new("ctrl-enter", OpenFindWindow, Some("ProjectFind")),
        KeyBinding::new("enter", OpenResult, Some("ProjectFindResults")),
        KeyBinding::new("down", NextResult, Some("ProjectFindResults")),
        KeyBinding::new("up", PreviousResult, Some("ProjectFindResults")),
    ]);
}

impl Client {
    pub(super) fn open_project_search(
        &mut self,
        replacing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.project_search
            && handle
                .update(cx, |dialog, window, cx| {
                    dialog.activate(replacing, window, cx)
                })
                .is_ok()
        {
            return;
        }
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let owner = self.main_window;
        let parent = native_handle(window);
        let seed = self.project_search_seed(cx);
        let dimensions = size(px(if replacing { 675. } else { 645. }), px(783.));
        let bounds = Bounds::new(
            window.bounds().center() - point(dimensions.width / 2., dimensions.height / 2.),
            dimensions,
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Find in Files".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(500.), px(320.))),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Dialog::new(owner, parent, repo, replacing, seed, window, cx)),
        ) {
            Ok(handle) => self.project_search = Some(handle),
            Err(error) => {
                self.report_push_error(format!("Cannot open project search: {error}"), cx)
            }
        }
    }
}

type Location = (PathBuf, [u8; 32], std::ops::Range<usize>);

enum SearchUpdate {
    Matches(Vec<FileMatches>),
    Finished(Result<bool, rustgit_client::git::GitError>),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    Project,
    Module,
    Directory,
    OpenFiles,
    ChangedFiles,
}

#[derive(Default)]
struct Report {
    replaced: usize,
    files: usize,
    failures: usize,
    first_error: Option<String>,
}

impl Report {
    fn record(&mut self, edit: &Edit, result: Result<(), rustgit_client::git::GitError>) {
        match result {
            Ok(()) => {
                self.replaced += edit.ranges.len();
                self.files += 1;
            }
            Err(error) => {
                self.failures += 1;
                if self.first_error.is_none() {
                    self.first_error = Some(format!("{}: {error}", edit.path.display()));
                }
            }
        }
    }

    fn message(&self) -> String {
        let completed = format!(
            "Replaced {} matches in {} files.",
            self.replaced, self.files
        );
        self.first_error
            .as_ref()
            .map_or(completed.clone(), |error| {
                format!("{completed} {} files skipped. {error}", self.failures)
            })
    }
}

pub(super) struct Dialog {
    ownership: Option<Ownership>,
    owner: WindowHandle<Client>,
    repo: Repository,
    query: Entity<Editor>,
    replacement: Entity<Editor>,
    mask: Entity<Editor>,
    mask_enabled: bool,
    mask_menu: bool,
    results_focus: FocusHandle,
    replacing: bool,
    options: Options,
    matcher: Option<Matcher>,
    preserve_case: bool,
    scope: Scope,
    scope_menu: bool,
    directory: Option<PathBuf>,
    pinned: bool,
    activated: bool,
    choosing_directory: bool,
    applying: bool,
    query_revision: u64,
    mask_revision: u64,
    task: Option<Task<()>>,
    cancellation: Option<Cancellation>,
    results: Results,
    rows: Vec<(usize, usize)>,
    selected: usize,
    scroll: UniformListScrollHandle,
    status: String,
    feedback: String,
    invalid: bool,
    preview: Option<(PathBuf, [u8; 32], Entity<Editor>)>,
    preview_task: Option<Task<()>>,
    jump: Option<Location>,
}

impl Dialog {
    fn new(
        owner: WindowHandle<Client>,
        parent: isize,
        repo: Repository,
        replacing: bool,
        seed: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| {
            let mut query = Editor::new("Find", false, cx);
            if !seed.is_empty() {
                query.set_text(seed, true, cx);
            }
            query
        });
        let query_revision = query.read(cx).revision();
        let replacement = cx.new(|cx| Editor::new("Replace", false, cx));
        let mask = cx.new(|cx| {
            let mut mask = Editor::new("", false, cx);
            mask.set_text("*.xml".into(), false, cx);
            mask.set_read_only(true);
            mask
        });
        let mask_revision = mask.read(cx).revision();
        crate::modal::enable_titlebar_drag(window);
        let mut dialog = Self {
            ownership: Some(Ownership::popup(window, parent)),
            owner,
            repo,
            query,
            replacement,
            mask,
            mask_enabled: false,
            mask_menu: false,
            results_focus: cx.focus_handle(),
            replacing,
            options: Options::default(),
            matcher: None,
            preserve_case: false,
            scope: Scope::Project,
            scope_menu: false,
            directory: None,
            pinned: false,
            activated: false,
            choosing_directory: false,
            applying: false,
            query_revision,
            mask_revision,
            task: None,
            cancellation: None,
            results: Results::default(),
            rows: Vec::new(),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            status: String::new(),
            feedback: String::new(),
            invalid: false,
            preview: None,
            preview_task: None,
            jump: None,
        };
        dialog.activate(replacing, window, cx);
        cx.observe(&dialog.query, |dialog, field, cx| {
            let revision = field.read(cx).revision();
            if dialog.query_revision != revision {
                dialog.query_revision = revision;
                dialog.feedback.clear();
                dialog.search(cx);
            } else {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&dialog.mask, |dialog, field, cx| {
            let revision = field.read(cx).revision();
            if dialog.mask_revision != revision {
                dialog.mask_revision = revision;
                dialog.feedback.clear();
                dialog.search(cx);
            }
        })
        .detach();
        cx.observe(&dialog.replacement, |_, _, cx| cx.notify())
            .detach();
        cx.subscribe_in(
            &dialog.query,
            window,
            |dialog, _, _: &Submitted, window, cx| dialog.open_result(window, cx),
        )
        .detach();
        cx.subscribe_in(
            &dialog.replacement,
            window,
            |dialog, _, _: &Submitted, _, cx| dialog.apply(false, cx),
        )
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.read_with(cx, |dialog, _| !dialog.applying)
                .unwrap_or(true)
        });
        cx.observe_window_activation(window, |dialog, window, _| {
            if window.is_window_active() {
                dialog.activated = true;
            } else if dialog.activated
                && !dialog.pinned
                && !dialog.applying
                && !dialog.choosing_directory
            {
                window.remove_window();
            }
        })
        .detach();
        cx.on_release(|dialog, cx| {
            dialog.cancel_search();
            dialog.ownership.take();
            let owner = dialog.owner;
            let jump = dialog.jump.take();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, window, cx| {
                    client.project_search = None;
                    if let Some((path, fingerprint, range)) = jump {
                        window.activate_window();
                        client.jump_to_search_result(path, fingerprint, range, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        dialog.search(cx);
        dialog
    }

    fn activate(&mut self, replacing: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.applying {
            self.replacing = replacing;
            window.set_window_title(if replacing {
                "Replace in Files"
            } else {
                "Find in Files"
            });
            self.query.update(cx, |query, cx| {
                let end = query.text().len();
                query.select_range(0..end, cx);
                window.focus(&query.focus);
            });
        }
        window.activate_window();
        cx.notify();
    }

    fn cancel_search(&mut self) {
        if let Some(token) = self.cancellation.take() {
            token.cancel();
        }
        self.task.take();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.cancel_search();
        self.results = Results::default();
        self.rows = Vec::new();
        self.preview_task.take();
        self.preview.take();
        self.selected = 0;
        self.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        let query = self.query.read(cx).text_owned();
        self.status.clear();
        self.invalid = false;
        self.matcher = None;
        let matcher = match self.options.compile(&query) {
            Ok(Some(matcher)) => matcher,
            Ok(None) => {
                cx.notify();
                return;
            }
            Err(error) => {
                self.invalid = true;
                self.status = error.into();
                cx.notify();
                return;
            }
        };
        self.matcher = Some(matcher.clone());
        let mut filter = Filter::default();
        if self.mask_enabled {
            let mask = Filter::file_mask(&self.mask.read(cx).text());
            match mask {
                Ok(mask) => filter.mask = mask,
                Err(error) => {
                    self.status = error.into();
                    cx.notify();
                    return;
                }
            }
        }
        let scope = self.scope;
        if scope == Scope::Directory {
            filter.directory = self.directory.clone();
        }
        self.status = "Searching…".into();
        let repo = self.repo.clone();
        let owner = self.owner;
        let token = Cancellation::new();
        self.cancellation = Some(token.clone());
        let executor = cx.background_executor().clone();
        self.task = Some(cx.spawn(async move |this, cx| {
            executor.timer(Duration::from_millis(110)).await;
            let open = owner
                .update(cx, |client, _, cx| {
                    match scope {
                        Scope::Module => filter.directory = client.search_module_directory(),
                        Scope::OpenFiles => filter.paths = Some(client.search_open_paths()),
                        Scope::ChangedFiles => {
                            filter.paths = Some(
                                client
                                    .snapshot
                                    .changes
                                    .iter()
                                    .map(|change| change.path.clone())
                                    .collect(),
                            )
                        }
                        _ => {}
                    }
                    client.search_open_documents(cx)
                })
                .unwrap_or_default();
            let (sender, receiver) = async_channel::bounded(2);
            executor
                .spawn(async move {
                    let result = token.run(|| {
                        repo.search_project(&matcher, &open, &filter, |files| {
                            sender.send_blocking(SearchUpdate::Matches(files)).is_ok()
                        })
                    });
                    let _ = sender.send_blocking(SearchUpdate::Finished(result));
                })
                .detach();
            while let Ok(update) = receiver.recv().await {
                let finished = matches!(update, SearchUpdate::Finished(_));
                if this
                    .update(cx, |dialog, cx| dialog.update_search(update, cx))
                    .is_err()
                    || finished
                {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn update_search(&mut self, update: SearchUpdate, cx: &mut Context<Self>) {
        match update {
            SearchUpdate::Matches(files) => {
                let first = self.results.files.len();
                self.rows
                    .extend(files.iter().enumerate().flat_map(|(file, item)| {
                        (0..item.hits.len()).map(move |hit| (first + file, hit))
                    }));
                self.results.files.extend(files);
                self.status = format!("{} · Searching…", self.match_count());
                if first == 0 {
                    self.update_preview(cx);
                }
            }
            SearchUpdate::Finished(result) => {
                self.cancellation.take();
                self.status = match result {
                    Ok(true) => {
                        self.results.truncated = true;
                        format!(
                            "Showing {} matches. Refine the search to replace all.",
                            self.rows.len()
                        )
                    }
                    Ok(false) if self.rows.is_empty() => String::new(),
                    Ok(false) => self.match_count(),
                    Err(error) => {
                        self.results.truncated = true;
                        self.matcher = None;
                        error.to_string()
                    }
                };
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!(
                        "PROJECT_SEARCH matches={} files={} truncated={}",
                        self.rows.len(),
                        self.results.files.len(),
                        self.results.truncated,
                    );
                }
            }
        }
        cx.notify();
    }

    fn match_count(&self) -> String {
        let matches = self.rows.len();
        let files = self.results.files.len();
        format!(
            "{matches} {} in {files} {}",
            if matches == 1 { "match" } else { "matches" },
            if files == 1 { "file" } else { "files" },
        )
    }

    fn open_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        if let Some(&(file, hit)) = self.rows.get(self.selected) {
            let file = &self.results.files[file];
            let location = (
                file.path.clone(),
                file.fingerprint,
                file.hits[hit].range.clone(),
            );
            if self.pinned {
                let (path, fingerprint, range) = location;
                let _ = self.owner.update(cx, |client, window, cx| {
                    window.activate_window();
                    client.jump_to_search_result(path, fingerprint, range, cx);
                });
            } else {
                self.jump = Some(location);
                window.remove_window();
            }
        }
    }

    fn apply(&mut self, all: bool, cx: &mut Context<Self>) {
        if !self.replacing
            || self.applying
            || self.cancellation.is_some()
            || self.rows.is_empty()
            || all && self.results.truncated
        {
            return;
        }
        let Some(matcher) = self
            .matcher
            .clone()
            .map(|matcher| matcher.with_preserve_case(self.preserve_case))
        else {
            return;
        };
        let edits: Vec<_> = if all {
            self.results
                .files
                .iter()
                .map(|file| Edit {
                    path: file.path.clone(),
                    fingerprint: file.fingerprint,
                    ranges: file.hits.iter().map(|hit| hit.range.clone()).collect(),
                    matcher: matcher.clone(),
                })
                .collect()
        } else {
            let (file, hit) = self.rows[self.selected];
            let file = &self.results.files[file];
            vec![Edit {
                path: file.path.clone(),
                fingerprint: file.fingerprint,
                ranges: vec![file.hits[hit].range.clone()],
                matcher,
            }]
        };
        let replacement = self.replacement.read(cx).text_owned();
        let result = self.owner.update(cx, |client, _, cx| {
            if client.busy
                || client
                    .repo
                    .as_ref()
                    .is_none_or(|repo| repo.root != self.repo.root)
            {
                return None;
            }
            let mut report = Report::default();
            let pending: Vec<_> = edits
                .into_iter()
                .filter_map(|edit| {
                    if let Some(result) = client.replace_open_search_match(&edit, &replacement, cx)
                    {
                        report.record(&edit, result);
                        None
                    } else {
                        Some(edit)
                    }
                })
                .collect();
            let owner = client.main_window;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, _, cx| client.flush_editor_saves(cx));
            });
            Some((pending, report))
        });
        let Ok(Some((pending, mut report))) = result else {
            self.feedback = "The project is busy. Try again.".into();
            cx.notify();
            return;
        };
        self.applying = true;
        self.feedback = "Replacing…".into();
        self.query.update(cx, |field, _| field.set_read_only(true));
        self.replacement
            .update(cx, |field, _| field.set_read_only(true));
        let repo = self.repo.clone();
        let owner = self.owner;
        let task = cx.background_executor().spawn(async move {
            for edit in pending {
                let result = repo.replace_project_matches(&edit, &replacement);
                report.record(&edit, result);
            }
            report
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let report = task.await;
            let _ = this.update(cx, |dialog, cx| {
                dialog.applying = false;
                dialog.feedback = report.message();
                dialog
                    .query
                    .update(cx, |field, _| field.set_read_only(false));
                dialog
                    .replacement
                    .update(cx, |field, _| field.set_read_only(false));
                let _ = owner.update(cx, |client, _, cx| client.request(Request::Status, cx));
                dialog.search(cx);
            });
        }));
        cx.notify();
    }

    fn move_result(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.rows.len() - 1);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Center);
        window.focus(&self.results_focus);
        self.update_preview(cx);
        cx.notify();
    }

    fn update_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_task.take();
        let Some(&(file, hit)) = self.rows.get(self.selected) else {
            self.preview.take();
            return;
        };
        let file = &self.results.files[file];
        let range = file.hits[hit].range.clone();
        if let Some((path, fingerprint, editor)) = &self.preview
            && *path == file.path
            && *fingerprint == file.fingerprint
        {
            editor.update(cx, |editor, cx| editor.reveal_search_preview(range, cx));
            return;
        }
        self.preview.take();
        let path = file.path.clone();
        let fingerprint = file.fingerprint;
        let repo = self.repo.clone();
        let open = self
            .owner
            .update(cx, |client, _, cx| client.search_open_documents(cx))
            .ok()
            .and_then(|mut open| open.remove(&path));
        let executor = cx.background_executor().clone();
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            let (path, text) = executor
                .spawn(async move {
                    let text = if let Some(open) = open {
                        (rustgit_client::editor_file::hash(&open) == fingerprint)
                            .then(|| open.as_ref().clone())
                    } else {
                        repo.editor_file(&path)
                            .ok()
                            .filter(|file| file.version.text_hash == fingerprint)
                            .map(|file| file.text)
                    };
                    (path, text)
                })
                .await;
            let _ = this.update(cx, |dialog, cx| {
                dialog.preview_task.take();
                if let Some(text) = text {
                    let editor = cx.new(|cx| {
                        let mut editor = Editor::file(text, true, cx)
                            .with_file_syntax(&path)
                            .with_line_numbers();
                        editor.reveal_search_preview(range, cx);
                        editor
                    });
                    dialog.preview = Some((path, fingerprint, editor));
                }
                cx.notify();
            });
        }));
    }

    fn choose_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.scope_menu = false;
        self.scope = scope;
        self.feedback.clear();
        self.search(cx);
    }

    fn choose_directory(&mut self, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.choosing_directory = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Search Directory".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |dialog, cx| {
                dialog.choosing_directory = false;
                if let Ok(Ok(Some(paths))) = result
                    && let Some(path) = paths.into_iter().next()
                {
                    if let Ok(relative) = path.strip_prefix(&dialog.repo.root) {
                        dialog.directory = Some(relative.to_owned());
                        dialog.choose_scope(Scope::Directory, cx);
                    } else {
                        dialog.feedback = "Choose a directory inside the repository.".into();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn toggle_pin(&mut self, pinned: bool, cx: &mut Context<Self>) {
        if self.pinned == pinned || self.applying {
            return;
        }
        self.pinned = pinned;
        cx.notify();
    }

    fn open_find_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() || self.applying {
            return;
        }
        self.toggle_pin(true, cx);
        window.focus(&self.results_focus);
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_results = !self.applying && !self.rows.is_empty();
        let can_replace = has_results && self.cancellation.is_none() && self.matcher.is_some();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x242629))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .key_context("ProjectFind")
            .on_action(cx.listener(|this, _: &CloseSearch, window, cx| {
                if this.scope_menu || this.mask_menu {
                    this.scope_menu = false;
                    this.mask_menu = false;
                    cx.notify();
                } else if !this.applying {
                    window.remove_window();
                }
            }))
            .on_action(
                cx.listener(|this, _: &OpenFindWindow, window, cx| {
                    this.open_find_window(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ResultsFocus, window, cx| this.move_result(0, window, cx)),
            )
            .child(self.header(cx))
            .when(self.mask_menu, |view| view.child(self.mask_presets(cx)))
            .child(self.search_fields(window, cx))
            .child(self.scopes(cx))
            .when(!self.feedback.is_empty(), |view| {
                view.child(
                    div()
                        .px(px(13.))
                        .text_color(rgb(0x88a7d7))
                        .child(self.feedback.clone()),
                )
            })
            .when(self.rows.is_empty(), |view| {
                view.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(MUTED))
                        .child(if !self.status.is_empty() {
                            self.status.clone()
                        } else if !self.query.read(cx).text().is_empty() {
                            "Nothing found".into()
                        } else {
                            String::new()
                        }),
                )
            })
            .when(!self.rows.is_empty(), |view| {
                view.child(self.result_list(window, cx))
                    .child(self.preview_view())
            })
            .child(
                div()
                    .h(px(33.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .border_t_1()
                    .border_color(rgb(0x2c2e31))
                    .gap(px(9.))
                    .px(px(14.))
                    .child(div().text_color(rgb(0x777b83)).child("Ctrl+Enter"))
                    .child(
                        button("Open in Find Window")
                            .h(px(24.))
                            .when(!has_results, |view| view.opacity(0.4))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_find_window(window, cx)
                                }),
                            ),
                    )
                    .when(self.replacing, |view| {
                        view.child(
                            button("Replace All")
                                .h(px(24.))
                                .when(!can_replace || self.results.truncated, |view| {
                                    view.opacity(0.4)
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.apply(true, cx))),
                        )
                        .child(
                            button("Replace")
                                .h(px(24.))
                                .when(can_replace, |view| {
                                    view.bg(rgb(0x356bd1))
                                        .border_color(rgb(0x4078e8))
                                        .text_color(rgb(0xffffff))
                                })
                                .when(!can_replace, |view| view.opacity(0.4))
                                .on_click(cx.listener(|this, _, _, cx| this.apply(false, cx))),
                        )
                    }),
            )
    }
}

impl Dialog {
    fn header(&self, cx: &mut Context<Self>) -> Div {
        div()
            .h(px(34.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(9.))
            .pl(px(20.))
            .pr(px(14.))
            .relative()
            .child(crate::modal::drag_region())
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(if self.replacing {
                        "Replace in Files"
                    } else {
                        "Find in Files"
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child(self.status.clone()),
            )
            .child(
                div()
                    .id("toggle-file-mask")
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(checkbox(self.mask_enabled))
                    .child("File mask:")
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.applying {
                            return;
                        }
                        this.mask_enabled = !this.mask_enabled;
                        this.mask.update(cx, |field, cx| {
                            field.set_read_only(!this.mask_enabled);
                            if this.mask_enabled {
                                let end = field.text().len();
                                field.select_range(0..end, cx);
                                window.focus(&field.focus);
                            }
                        });
                        this.search(cx);
                    })),
            )
            .child(
                div()
                    .id("file-mask-pattern")
                    .occlude()
                    .w(px(76.))
                    .h(px(24.))
                    .flex_shrink_0()
                    .border_1()
                    .border_color(rgb(0x3e4146))
                    .rounded(px(3.))
                    .bg(rgb(0x191a1c))
                    .pl(px(5.))
                    .pr(px(4.))
                    .flex()
                    .items_center()
                    .when(!self.mask_enabled, |view| view.opacity(0.6))
                    .child(div().flex_1().min_w_0().h(px(20.)).child(self.mask.clone()))
                    .child(
                        tool("down", "File mask presets")
                            .size(px(18.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.applying {
                                    this.mask_menu = !this.mask_menu;
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(
                tool("search-filter", "Search scope")
                    .size(px(22.))
                    .when(self.scope_menu, |view| view.bg(rgb(0x34363a)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.scope_menu = !this.scope_menu;
                        cx.notify();
                    })),
            )
            .child(
                tool("pin-tab", "Pin search window")
                    .size(px(22.))
                    .when(self.pinned, |view| view.bg(rgb(0x2e436e)))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pin(!this.pinned, cx))),
            )
    }

    fn mask_presets(&self, cx: &mut Context<Self>) -> Div {
        div().flex().justify_end().gap(px(5.)).px(px(14.)).children(
            ["*", "*.rs", "*.md", "*.txt", "*.xml"].map(|mask| {
                scope_button(mask, false).on_click(cx.listener(move |dialog, _, _, cx| {
                    if dialog.applying {
                        return;
                    }
                    dialog.mask_menu = false;
                    dialog.mask_enabled = true;
                    dialog.mask.update(cx, |field, cx| {
                        field.set_read_only(false);
                        field.set_text(mask.to_owned(), false, cx);
                    });
                    cx.notify();
                }))
            }),
        )
    }

    fn search_fields(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let search_tools = div()
            .when(!self.query.read(cx).text().is_empty(), |view| {
                view.child(
                    tool("close", "Clear project search")
                        .size(px(21.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.applying {
                                return;
                            }
                            this.query.update(cx, |field, cx| {
                                field.set_text(String::new(), false, cx);
                                window.focus(&field.focus);
                            });
                        })),
                )
            })
            .child(search_widgets::multiline_tool(
                self.query.clone(),
                cx,
                "Multiline project search",
            ))
            .children(SearchOption::ALL.map(|option| {
                option
                    .view(self.options)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.applying {
                            option.toggle(&mut this.options);
                            this.feedback.clear();
                            this.search(cx);
                        }
                    }))
            }));
        let replace_tools = div()
            .when(!self.replacement.read(cx).text().is_empty(), |view| {
                view.child(
                    tool("close", "Clear project replacement")
                        .size(px(21.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.applying {
                                return;
                            }
                            this.replacement.update(cx, |field, cx| {
                                field.set_text(String::new(), false, cx);
                                window.focus(&field.focus);
                            });
                        })),
                )
            })
            .child(search_widgets::multiline_tool(
                self.replacement.clone(),
                cx,
                "Multiline project replacement",
            ))
            .child(
                search_widgets::toggle(
                    "Aᴀ",
                    "Preserve case",
                    self.preserve_case && !self.options.regex,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.applying {
                        this.preserve_case = !this.preserve_case;
                        cx.notify();
                    }
                })),
            );
        div()
            .px(px(7.))
            .pt(px(5.))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(8.))
            .child(
                search_widgets::field(
                    self.query.clone(),
                    search_tools,
                    31.,
                    self.invalid,
                    window,
                    cx,
                )
                .flex_none(),
            )
            .when(self.replacing, |view| {
                view.child(
                    search_widgets::field(
                        self.replacement.clone(),
                        replace_tools,
                        28.,
                        false,
                        window,
                        cx,
                    )
                    .flex_none(),
                )
            })
    }

    fn scopes(&self, cx: &mut Context<Self>) -> Div {
        let custom = matches!(self.scope, Scope::OpenFiles | Scope::ChangedFiles);
        div()
            .px(px(20.))
            .pt(px(9.))
            .pb(px(5.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        scope_button("In Project", self.scope == Scope::Project).on_click(
                            cx.listener(|this, _, _, cx| this.choose_scope(Scope::Project, cx)),
                        ),
                    )
                    .child(
                        scope_button("Module", self.scope == Scope::Module).on_click(
                            cx.listener(|this, _, _, cx| this.choose_scope(Scope::Module, cx)),
                        ),
                    )
                    .child(
                        scope_button("Directory", self.scope == Scope::Directory)
                            .on_click(cx.listener(|this, _, _, cx| this.choose_directory(cx))),
                    )
                    .child(
                        scope_button("Scope", custom || self.scope_menu).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.scope_menu = !this.scope_menu;
                                cx.notify();
                            },
                        )),
                    )
                    .when(self.scope == Scope::Directory, |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(MUTED))
                                .child(
                                    self.directory
                                        .as_ref()
                                        .map(|path| path.display().to_string())
                                        .unwrap_or_default(),
                                ),
                        )
                    })
                    .when(custom && !self.scope_menu, |row| {
                        row.child(div().text_color(rgb(MUTED)).child(
                            if self.scope == Scope::OpenFiles {
                                "Open Files"
                            } else {
                                "Changed Files"
                            },
                        ))
                    }),
            )
            .when(self.scope_menu, |view| {
                view.child(
                    div()
                        .flex()
                        .gap(px(5.))
                        .pl(px(8.))
                        .child(
                            scope_button("Open Files", self.scope == Scope::OpenFiles).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.choose_scope(Scope::OpenFiles, cx)
                                }),
                            ),
                        )
                        .child(
                            scope_button("Changed Files", self.scope == Scope::ChangedFiles)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.choose_scope(Scope::ChangedFiles, cx)
                                })),
                        ),
                )
            })
    }

    fn result_list(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let controls = if self.replacing { 166. } else { 112. };
        let height = ((window.bounds().size.height - px(controls)) * 0.32).max(px(48.));
        crate::scrollbar::list_view(
            uniform_list(
                "project-search-results",
                self.rows.len(),
                cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                    range
                        .map(|index| {
                            let (file, hit) = this.rows[index];
                            let file = &this.results.files[file];
                            let hit = &file.hits[hit];
                            let filename = file
                                .path
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or_default();
                            let snippet = StyledText::new(hit.snippet.clone()).with_highlights(
                                (!hit.snippet_match.is_empty()).then(|| {
                                    (
                                        hit.snippet_match.clone(),
                                        HighlightStyle {
                                            color: Some(rgb(0x191a1c).into()),
                                            background_color: Some(rgb(0xc8a652).into()),
                                            ..Default::default()
                                        },
                                    )
                                }),
                            );
                            div()
                                .id(index)
                                .w_full()
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .px(px(16.))
                                .hover(|view| view.bg(rgb(0x32343a)))
                                .when(
                                    index == this.selected && this.results_focus.is_focused(window),
                                    |row| row.bg(rgb(SELECTED)),
                                )
                                .child(div().flex_1().min_w_0().truncate().child(snippet))
                                .child(
                                    div()
                                        .max_w(relative(0.4))
                                        .min_w_0()
                                        .flex()
                                        .gap(px(4.))
                                        .text_color(rgb(MUTED))
                                        .child(super::editor_ui::tab_title(
                                            filename.to_owned().into(),
                                        ))
                                        .child(div().flex_shrink_0().child(hit.line.to_string())),
                                )
                                .on_click(cx.listener(
                                    move |this, event: &ClickEvent, window, cx| {
                                        this.selected = index;
                                        if event.click_count() == 2 {
                                            this.open_result(window, cx);
                                        } else {
                                            window.focus(&this.results_focus);
                                            this.update_preview(cx);
                                            cx.notify();
                                        }
                                    },
                                ))
                        })
                        .collect()
                }),
            ),
            &self.scroll,
        )
        .flex_none()
        .h(height)
        .min_h(height)
        .flex_shrink_0()
        .track_focus(&self.results_focus)
        .key_context("ProjectFindResults")
        .on_action(cx.listener(|this, _: &OpenResult, window, cx| this.open_result(window, cx)))
        .on_action(cx.listener(|this, _: &NextResult, window, cx| this.move_result(1, window, cx)))
        .on_action(
            cx.listener(|this, _: &PreviousResult, window, cx| this.move_result(-1, window, cx)),
        )
    }

    fn preview_view(&self) -> Div {
        let (file, _) = self.rows[self.selected];
        let path = &self.results.files[file].path;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let directory = path
            .parent()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().mx(px(13.)).h(px(1.)).bg(rgb(0x34363b)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(36.))
                    .px(px(24.))
                    .gap(px(7.))
                    .child(div().flex_shrink_0().child(name))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(MUTED))
                            .child(directory),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(rgb(PANEL))
                    .when_some(self.preview.as_ref(), |view, (_, _, editor)| {
                        view.child(editor.clone())
                    })
                    .when(self.preview_task.is_some(), |view| {
                        view.flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(MUTED))
                            .child("Loading…")
                    }),
            )
    }
}

fn scope_button(label: &'static str, selected: bool) -> Stateful<Div> {
    div()
        .id(label)
        .h(px(24.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .when(selected, |view| view.bg(rgb(0x46484c)))
        .hover(|view| view.bg(rgb(0x3a3d42)))
        .child(label)
}
