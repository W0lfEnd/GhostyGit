use super::*;
use crate::modal::{Ownership, native_handle};
use rustgit_client::{git::GitError, navigation::Directory};
use std::collections::{BTreeMap, BTreeSet};

actions!(
    log_paths,
    [
        Accept, Cancel, Next, Previous, Down, Up, Left, Right, Toggle, First, Last
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("LogPaths")),
        KeyBinding::new("escape", Cancel, Some("LogPaths")),
        KeyBinding::new("tab", Next, Some("LogPaths")),
        KeyBinding::new("shift-tab", Previous, Some("LogPaths")),
        KeyBinding::new("down", Down, Some("LogPathsTree")),
        KeyBinding::new("up", Up, Some("LogPathsTree")),
        KeyBinding::new("left", Left, Some("LogPathsTree")),
        KeyBinding::new("right", Right, Some("LogPathsTree")),
        KeyBinding::new("space", Toggle, Some("LogPaths")),
        KeyBinding::new("home", First, Some("LogPathsTree")),
        KeyBinding::new("end", Last, Some("LogPathsTree")),
    ]);
}

impl Client {
    pub(super) fn open_log_paths(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.log_paths.is_some() {
            return;
        }
        let Some(repo) = &self.repo else {
            return;
        };
        let selected = self
            .log_filters
            .filters
            .paths
            .iter()
            .filter_map(|path| repo.log_relative_path(path).ok())
            .map(|path| {
                if path == std::path::Path::new(".") {
                    PathBuf::new()
                } else {
                    path
                }
            })
            .collect();
        let owner = window
            .window_handle()
            .downcast::<Client>()
            .expect("the main window");
        let name = repo.name();
        let parent = native_handle(window);
        let dimensions = size(px(480.), px(430.));
        let bounds = Bounds::new(
            window.bounds().center() - point(dimensions.width / 2., dimensions.height / 2.),
            dimensions,
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Select Paths to Filter by".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| LogPaths::new(owner, name, selected, parent, window, cx)),
        ) {
            Ok(dialog) => self.log_paths = Some(dialog),
            Err(error) => {
                self.report_push_error(format!("Cannot open the path chooser: {error}"), cx)
            }
        }
    }
}

#[derive(Clone)]
struct Row {
    path: PathBuf,
    label: String,
    depth: usize,
    directory: bool,
    more: bool,
}
pub(super) struct LogPaths {
    ownership: Option<Ownership>,
    owner: WindowHandle<Client>,
    controls: [FocusHandle; 3],
    name: String,
    directories: BTreeMap<PathBuf, Directory>,
    expanded: BTreeSet<PathBuf>,
    selected: BTreeSet<PathBuf>,
    rows: Vec<Row>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    queue: VecDeque<(PathBuf, usize)>,
    pending: Option<(PathBuf, usize)>,
    error: Option<String>,
    result: Option<Vec<PathBuf>>,
}
impl LogPaths {
    fn new(
        owner: WindowHandle<Client>,
        name: String,
        selected: BTreeSet<PathBuf>,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls = std::array::from_fn(|_| cx.focus_handle());
        window.focus(&controls[0]);
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner;
            let result = this.result.take();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, window, cx| {
                    client.log_paths = None;
                    window.activate_window();
                    window.focus(&client.focus);
                    if let Some(paths) = result {
                        client.log_filters.filters.paths = paths;
                        client.filter_commits(cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        let mut this = Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            controls,
            name,
            directories: BTreeMap::new(),
            expanded: BTreeSet::from([PathBuf::new()]),
            selected,
            rows: Vec::new(),
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            queue: VecDeque::new(),
            pending: None,
            error: None,
            result: None,
        };
        this.rebuild();
        this.enqueue(PathBuf::new(), 0, cx);
        this
    }
    fn enqueue(&mut self, path: PathBuf, offset: usize, cx: &mut Context<Self>) {
        let key = (path, offset);
        if self.pending.as_ref() != Some(&key) && !self.queue.contains(&key) {
            self.queue.push_back(key);
        }
        self.next_read(cx);
    }
    fn next_read(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some((path, offset)) = self.queue.pop_front() else {
            return;
        };
        self.pending = Some((path.clone(), offset));
        let owner = self.owner;
        cx.defer(move |cx| {
            let _ = owner.update(cx, |client, _, cx| {
                client.request(Request::LogPathDirectory(path, offset), cx)
            });
        });
        cx.notify();
    }
    pub(super) fn receive(&mut self, result: Result<Response, GitError>, cx: &mut Context<Self>) {
        let pending = self.pending.take();
        match result {
            Ok(Response::LogPathDirectory(mut directory))
                if pending.as_ref() == Some(&(directory.path.clone(), directory.offset)) =>
            {
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!(
                        "LOG_PATHS path={:?} offset={} entries={:?} more={}",
                        directory.path,
                        directory.offset,
                        directory
                            .entries
                            .iter()
                            .take(100)
                            .map(|entry| &entry.path)
                            .collect::<Vec<_>>(),
                        directory.more
                    );
                }
                let bytes: usize = self
                    .directories
                    .values()
                    .flat_map(|directory| &directory.entries)
                    .map(|entry| entry.path.as_os_str().len() + std::mem::size_of_val(entry))
                    .sum();
                let incoming: usize = directory
                    .entries
                    .iter()
                    .map(|entry| entry.path.as_os_str().len() + std::mem::size_of_val(entry))
                    .sum();
                if bytes + incoming > 4 * 1024 * 1024 {
                    self.error = Some("Collapse folders to reduce the chooser size.".into());
                } else if directory.offset == 0 {
                    self.directories.insert(directory.path.clone(), directory);
                    self.error = None;
                } else if let Some(previous) = self.directories.get_mut(&directory.path) {
                    for entry in directory.entries.drain(..) {
                        if !previous.entries.iter().any(|old| old.path == entry.path) {
                            previous.entries.push(entry);
                        }
                    }
                    previous.more = directory.more;
                    self.error = None;
                }
                self.rebuild();
            }
            Err(error) => self.error = Some(error.to_string()),
            _ => {}
        }
        self.next_read(cx);
        cx.notify();
    }
    fn rebuild(&mut self) {
        let key = self
            .rows
            .get(self.cursor)
            .map(|row| (row.path.clone(), row.more));
        let mut rows = vec![Row {
            path: PathBuf::new(),
            label: self.name.clone(),
            depth: 0,
            directory: true,
            more: false,
        }];
        self.append(&PathBuf::new(), 1, &mut rows);
        self.cursor = key
            .and_then(|key| {
                rows.iter()
                    .position(|row| (row.path.clone(), row.more) == key)
            })
            .unwrap_or(0);
        self.rows = rows;
    }
    fn append(&self, parent: &std::path::Path, depth: usize, rows: &mut Vec<Row>) {
        if !self.expanded.contains(parent) {
            return;
        }
        let Some(directory) = self.directories.get(parent) else {
            return;
        };
        for entry in &directory.entries {
            rows.push(Row {
                path: entry.path.clone(),
                label: entry
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                depth,
                directory: entry.directory,
                more: false,
            });
            if entry.directory {
                self.append(&entry.path, depth + 1, rows);
            }
        }
        if directory.more {
            rows.push(Row {
                path: parent.to_owned(),
                label: "Load more…".into(),
                depth,
                directory: false,
                more: true,
            });
        }
    }
    fn expand(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index).cloned() else {
            return;
        };
        if row.more {
            let offset = self
                .directories
                .get(&row.path)
                .map_or(0, |directory| directory.entries.len());
            self.enqueue(row.path, offset, cx);
            return;
        }
        if !row.directory {
            return;
        }
        if !self.expanded.insert(row.path.clone()) {
            self.expanded.retain(|path| !path.starts_with(&row.path));
            self.directories
                .retain(|path, _| !path.starts_with(&row.path));
            self.queue.retain(|(path, _)| !path.starts_with(&row.path));
        } else if !self.directories.contains_key(&row.path) {
            self.enqueue(row.path, 0, cx);
        }
        self.rebuild();
        cx.notify();
    }
    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index).cloned() else {
            return;
        };
        if row.more {
            self.expand(index, cx);
            return;
        }
        if self
            .selected
            .iter()
            .any(|path| path != &row.path && row.path.starts_with(path))
        {
            return;
        }
        if !self.selected.remove(&row.path) {
            let below = self.selected.iter().any(|path| path.starts_with(&row.path));
            if self.selected.len() >= 100 && !below {
                self.error = Some("You have added 100 elements. No more is allowed.".into());
                cx.notify();
                return;
            }
            self.selected.retain(|path| !path.starts_with(&row.path));
            self.selected.insert(row.path);
        }
        self.error = None;
        cx.notify();
    }
    fn accept(&mut self, _: &Accept, window: &mut Window, _: &mut Context<Self>) {
        if self.controls[2].is_focused(window) {
            window.remove_window();
            return;
        }
        if self.selected.is_empty() {
            return;
        }
        self.result = Some(
            self.selected
                .iter()
                .map(|path| {
                    if path.as_os_str().is_empty() {
                        PathBuf::from(".")
                    } else {
                        path.clone()
                    }
                })
                .collect(),
        );
        window.remove_window();
    }
    fn move_row(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.cursor = (self.cursor as isize + delta)
            .clamp(0, self.rows.len().saturating_sub(1) as isize) as usize;
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Center);
        cx.notify();
    }
    fn horizontal(&mut self, right: bool, cx: &mut Context<Self>) {
        let row = self.rows[self.cursor].clone();
        if row.directory && self.expanded.contains(&row.path) != right {
            self.expand(self.cursor, cx);
        } else if right && row.directory && self.cursor + 1 < self.rows.len() {
            self.move_row(1, cx);
        } else if !right
            && let Some(parent) = row.path.parent()
            && let Some(index) = self
                .rows
                .iter()
                .position(|row| row.path == parent && !row.more)
        {
            self.cursor = index;
            self.scroll.scroll_to_item(index, ScrollStrategy::Center);
            cx.notify();
        }
    }
    fn traverse(&self, delta: isize, window: &mut Window) {
        let index = self
            .controls
            .iter()
            .position(|control| control.is_focused(window))
            .unwrap_or(0);
        window.focus(&self.controls[(index as isize + delta).rem_euclid(3) as usize]);
    }
}
impl Render for LogPaths {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("log-paths")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .p(px(20.))
            .gap(px(14.))
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .key_context("LogPaths")
            .child(crate::modal::drag_region())
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Select Paths to Filter by"),
            )
            .on_action(cx.listener(Self::accept))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, window, _| this.traverse(1, window)))
            .on_action(cx.listener(|this, _: &Previous, window, _| this.traverse(-1, window)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.move_row(1, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.move_row(-1, cx)))
            .on_action(cx.listener(|this, _: &Right, _, cx| this.horizontal(true, cx)))
            .on_action(cx.listener(|this, _: &Left, _, cx| this.horizontal(false, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| {
                this.cursor = 0;
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| {
                this.cursor = this.rows.len().saturating_sub(1);
                this.scroll
                    .scroll_to_item(this.cursor, ScrollStrategy::Bottom);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Toggle, window, cx| {
                if this.controls[0].is_focused(window) {
                    this.toggle(this.cursor, cx);
                } else {
                    this.accept(&Accept, window, cx);
                }
            }))
            .child(crate::scrollbar::list_view(
                uniform_list(
                    "log-paths-tree",
                    self.rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|index| {
                                let row = this.rows[index].clone();
                                let open = this.expanded.contains(&row.path);
                                let above = this
                                    .selected
                                    .iter()
                                    .any(|path| path != &row.path && row.path.starts_with(path));
                                let below = this
                                    .selected
                                    .iter()
                                    .any(|path| path != &row.path && path.starts_with(&row.path));
                                let checked = this.selected.contains(&row.path) || above || below;
                                div()
                                    .id(index)
                                    .w_full()
                                    .h(px(25.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .pl(px(5. + row.depth as f32 * 15.))
                                    .when(index == this.cursor, |view| view.bg(rgb(SELECTED)))
                                    .child(
                                        div()
                                            .id(("expand", index))
                                            .w(px(13.))
                                            .child(if row.directory {
                                                if open { icon("down") } else { icon("right") }
                                            } else {
                                                div()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.expand(index, cx)
                                            })),
                                    )
                                    .when(!row.more, |view| {
                                        view.child(
                                            div()
                                                .id(("check", index))
                                                .when(above || below, |view| view.opacity(0.45))
                                                .child(checkbox(checked))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle(index, cx)
                                                })),
                                        )
                                    })
                                    .child(if row.directory {
                                        icon("folder")
                                    } else if row.more {
                                        icon("file")
                                    } else {
                                        file_icon(&row.path)
                                    })
                                    .child(row.label)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            this.cursor = index;
                                            window.focus(&this.controls[0]);
                                            cx.notify();
                                        }),
                                    )
                                    .when(row.more, |view| {
                                        view.on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.expand(index, cx)
                                            }),
                                        )
                                    })
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(rgb(PANEL))
                .border_1()
                .border_color(rgb(BORDER))
                .track_focus(&self.controls[0])
                .key_context("LogPathsTree"),
                &self.scroll,
            ))
            .child(div().h(px(20.)).text_color(rgb(0xf57e84)).child(
                self.error.clone().unwrap_or_else(|| {
                    if self.pending.is_some() {
                        "Loading…".into()
                    } else {
                        String::new()
                    }
                }),
            ))
            .child(
                div().flex().justify_end().gap(px(8.)).children(
                    [("OK", 1), ("Cancel", 2)]
                        .into_iter()
                        .map(|(label, index)| {
                            button(label)
                                .track_focus(&self.controls[index])
                                .when(index == 1, |view| view.bg(rgb(0x2f5eb9)))
                                .when(index == 1 && self.selected.is_empty(), |view| {
                                    view.opacity(0.4)
                                })
                                .when(self.controls[index].is_focused(window), |view| {
                                    view.border_color(rgb(0x548af7))
                                })
                                .on_click(cx.listener(move |this, event, window, cx| {
                                    if matches!(event, ClickEvent::Mouse(_)) {
                                        if index == 1 {
                                            this.accept(&Accept, window, cx)
                                        } else {
                                            window.remove_window();
                                        }
                                    }
                                }))
                        }),
                ),
            )
    }
}
