use super::*;
use crate::scrollbar::ListScrollbar;
use rustgit_client::log_filter::{Filters, GraphOptions};
use std::ops::Range;

actions!(
    log_filters,
    [Next, Previous, Accept, Cancel, First, Last, Find]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", Next, Some("LogFilter && !LogFilterValues")),
        KeyBinding::new("up", Previous, Some("LogFilter && !LogFilterValues")),
        KeyBinding::new("enter", Accept, Some("LogFilter && !LogFilterValues")),
        KeyBinding::new("ctrl-enter", Accept, Some("LogFilterValues")),
        KeyBinding::new("escape", Cancel, Some("LogFilter")),
        KeyBinding::new("home", First, Some("LogFilter && !Editor")),
        KeyBinding::new("end", Last, Some("LogFilter && !Editor")),
        KeyBinding::new("ctrl-home", First, Some("LogFilter && !LogFilterValues")),
        KeyBinding::new("ctrl-end", Last, Some("LogFilter && !LogFilterValues")),
        KeyBinding::new("ctrl-f", Find, Some("LogFilter && !LogFilterValues")),
    ]);
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Text,
    Branch,
    User,
    Date,
    Paths,
    Values,
    Graph,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Branch,
    User,
    Paths,
}

pub(super) struct LogFilters {
    pub filters: Filters,
    pub menu: Option<Menu>,
    anchor: Point<Pixels>,
    focus: FocusHandle,
    search: Entity<Editor>,
    values: Entity<Editor>,
    cursor: usize,
    pointer: Option<Point<Pixels>>,
    scroll: UniformListScrollHandle,
    pub users: Option<Arc<rustgit_client::log_filter::Users>>,
    pub loading_users: bool,
    value_field: Field,
    choices: Arc<Vec<(String, Choice, bool)>>,
}

#[derive(Clone)]
enum Choice {
    All,
    Select,
    Branch(String),
    CompleteBranch(String),
    Regex,
    Case,
    User(String),
    Day,
    Week,
    PathsTree,
    Heading,
    Graph(GraphOptions),
    NoMerges,
}

impl LogFilters {
    pub(super) fn new(cx: &mut Context<Client>) -> Self {
        let search = cx.new(|cx| Editor::new("Search", false, cx));
        let values = cx.new(|cx| Editor::new("", true, cx));
        cx.observe(&search, |this, _, cx| {
            this.rebuild_log_choices(cx);
            this.log_filters.cursor = if this.log_filters.menu == Some(Menu::Graph) {
                1
            } else {
                0
            };
            this.log_filters
                .scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        })
        .detach();
        cx.observe(&values, |this, _, cx| {
            if this.log_filters.branch_values_open() {
                this.rebuild_log_choices(cx);
                this.log_filters.cursor = 0;
                this.log_filters
                    .scroll
                    .scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        Self {
            filters: Filters::default(),
            menu: None,
            anchor: point(px(0.), px(0.)),
            focus: cx.focus_handle(),
            search,
            values,
            cursor: 0,
            pointer: None,
            scroll: UniformListScrollHandle::new(),
            users: None,
            loading_users: false,
            value_field: Field::Branch,
            choices: Arc::new(Vec::new()),
        }
    }

    fn branch_values_open(&self) -> bool {
        self.menu == Some(Menu::Values) && self.value_field == Field::Branch
    }
}

fn branch_value_range(text: &str, caret: usize) -> Option<Range<usize>> {
    let before = text.get(..caret)?;
    let after = &text[caret..];
    let start = before.rfind(['\n', '|']).map_or(0, |index| index + 1);
    let end = caret + after.find(['\n', '|']).unwrap_or(after.len());
    let token = &text[start..end];
    let value = token.trim_start();
    let start = start + token.len() - value.len() + usize::from(value.starts_with('-'));
    let end = end - (token.len() - token.trim_end().len());
    (start < caret && caret <= end).then_some(start..end)
}

fn branch_match_rank(name: &str, query: &str) -> Option<u8> {
    let name = name.to_lowercase();
    if name == query {
        Some(0)
    } else if name.starts_with(query) {
        Some(1)
    } else if name.split('/').skip(1).any(|part| part.starts_with(query)) {
        Some(2)
    } else {
        name.contains(query).then_some(3)
    }
}

impl Client {
    pub(super) fn log_more_button(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.comparison_active
            || self.diff_open
            || self.commit_preview_active()
            || self.nav.preview.is_some()
            || self.editors.active_file_preview.is_some()
        {
            return div().w(px(26.)).into_any_element();
        }
        tool("more", "Log Options")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_log_filter(Menu::Graph, event.position, window, cx);
                }),
            )
            .into_any_element()
    }

    pub(super) fn desired_log_filters(&self, cx: &App) -> Filters {
        let mut filters = self.log_filters.filters.clone();
        filters.text = self.search.read(cx).text_owned();
        filters
    }

    fn open_log_filter(
        &mut self,
        menu: Menu,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = None;
        self.saved_menu = None;
        self.log_filters.menu = Some(menu);
        self.log_filters.anchor = point(
            position
                .x
                .min(window.viewport_size().width - px(350.))
                .max(px(5.)),
            position.y + px(20.),
        );
        self.log_filters.cursor = if menu == Menu::Graph { 1 } else { 0 };
        self.log_filters.pointer = None;
        self.log_filters
            .search
            .update(cx, |editor, cx| editor.set_text(String::new(), false, cx));
        window.focus(if matches!(menu, Menu::Branch | Menu::User) {
            &self.log_filters.search.read(cx).focus
        } else {
            &self.log_filters.focus
        });
        if menu == Menu::User && self.repo.is_some() {
            self.log_filters.loading_users = true;
            self.request(Request::LogUsers, cx);
        }
        self.rebuild_log_choices(cx);
        cx.notify();
    }

    pub(super) fn log_text_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("log-text-options")
            .px(px(3.))
            .rounded(px(3.))
            .cursor_pointer()
            .text_color(rgb(
                if self.log_filters.filters.regex || self.log_filters.filters.match_case {
                    BLUE
                } else {
                    MUTED
                },
            ))
            .hover(|view| view.bg(rgb(0x393b40)))
            .child(".*")
            .tooltip(|_, cx| cx.new(|_| Hint("Text Filter Settings".into())).into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_log_filter(Menu::Text, event.position, window, cx);
                }),
            )
    }

    pub(super) fn log_graph_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.log_filters.filters.graph != GraphOptions::Date
            || self.log_filters.filters.no_merges;
        div()
            .id("log-graph-options")
            .relative()
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .hover(|view| view.bg(rgb(0x393b40)))
            .child(icon("intelli-sort"))
            .when(active, |view| {
                view.child(
                    div()
                        .absolute()
                        .right(px(3.))
                        .bottom(px(3.))
                        .size(px(5.))
                        .rounded_full()
                        .bg(rgb(0x59a869)),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_log_filter(Menu::Graph, event.position, window, cx);
                }),
            )
    }

    pub(super) fn log_tab_title(&self) -> String {
        let mut parts = Vec::new();
        if !self.log_filters.filters.branches.is_empty() {
            parts.push(self.log_filters.filters.branches.join("|"));
        }
        if self.log_filters.filters.graph == GraphOptions::FirstParent {
            parts.push("--first-parent".into());
        }
        if self.log_filters.filters.unpushed_only {
            parts.push("Unpushed".into());
        }
        if parts.is_empty() {
            "Log".into()
        } else {
            format!("Log: {}", parts.join(", "))
        }
    }

    pub(super) fn log_branch_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = !self.log_filters.filters.branches.is_empty();
        let text = self.log_filters.filters.branches.join("|");
        let label: String = if text.chars().count() > 20 {
            text.chars().take(19).chain(['…']).collect()
        } else {
            text
        };
        div()
            .id("log-branch-filter")
            .flex()
            .gap(px(5.))
            .items_center()
            .px(px(4.))
            .h(px(28.))
            .rounded(px(3.))
            .cursor_pointer()
            .hover(|view| view.bg(rgb(0x393b40)))
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child(if selected { "Branch:" } else { "Branch" }),
            )
            .when(selected, |view| view.child(label))
            .child(icon("down"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_log_filter(Menu::Branch, event.position, window, cx);
                }),
            )
    }

    pub(super) fn log_detail_button(&self, menu: Menu, cx: &mut Context<Self>) -> impl IntoElement {
        let (name, value) = match menu {
            Menu::User => (
                "User",
                self.log_filters
                    .filters
                    .users
                    .iter()
                    .map(|value| if value == "*" { "me" } else { value })
                    .collect::<Vec<_>>()
                    .join("|"),
            ),
            Menu::Date => {
                let format = |value| {
                    chrono::DateTime::from_timestamp(value, 0)
                        .map(|date| {
                            date.with_timezone(&chrono::Local)
                                .format("%d/%m/%Y")
                                .to_string()
                        })
                        .unwrap_or_default()
                };
                let value = match (
                    self.log_filters.filters.after,
                    self.log_filters.filters.before,
                ) {
                    (Some(after), Some(before)) => format!("{}–{}", format(after), format(before)),
                    (Some(after), None) => format!("Since {}", format(after)),
                    (None, Some(before)) => format!("Until {}", format(before)),
                    _ => String::new(),
                };
                ("Date", value)
            }
            _ => {
                let paths = &self.log_filters.filters.paths;
                let value = paths
                    .first()
                    .map(|path| {
                        let first = path.to_string_lossy();
                        if paths.len() == 1 {
                            first.into_owned()
                        } else {
                            format!("{first} + {}", paths.len() - 1)
                        }
                    })
                    .unwrap_or_default();
                ("Paths", value)
            }
        };
        let selected = !value.is_empty();
        let value: String = if value.chars().count() > 30 {
            value.chars().take(29).chain(['…']).collect()
        } else {
            value
        };
        div()
            .id(name)
            .flex()
            .gap(px(5.))
            .items_center()
            .px(px(3.))
            .h(px(28.))
            .rounded(px(3.))
            .cursor_pointer()
            .hover(|view| view.bg(rgb(0x393b40)))
            .child(div().text_color(rgb(MUTED)).child(if selected {
                format!("{name}:")
            } else {
                name.into()
            }))
            .when(selected, |view| view.child(value))
            .child(icon("down"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_log_filter(menu, event.position, window, cx);
                }),
            )
    }

    fn log_choices(&self, _: &App) -> Arc<Vec<(String, Choice, bool)>> {
        self.log_filters.choices.clone()
    }

    pub(super) fn rebuild_log_choices(&mut self, cx: &App) {
        self.log_filters.choices =
            Arc::new(
                if self.log_filters.menu.is_some_and(|menu| {
                    menu != Menu::Values || self.log_filters.branch_values_open()
                }) {
                    self.compute_log_choices(cx)
                } else {
                    Vec::new()
                },
            );
        self.log_filters.cursor = self
            .log_filters
            .cursor
            .min(self.log_filters.choices.len().saturating_sub(1));
    }

    fn compute_log_choices(&self, cx: &App) -> Vec<(String, Choice, bool)> {
        if self.log_filters.branch_values_open() {
            let editor = self.log_filters.values.read(cx);
            let text = editor.text();
            let caret = editor.selection_state().caret;
            let Some(range) = branch_value_range(&text, caret) else {
                return Vec::new();
            };
            let query = text[range.start..caret].to_lowercase();
            let matches = self.matching_log_branches(&query);
            if caret == range.end && matches.first().is_some_and(|name| *name == &text[range]) {
                return Vec::new();
            }
            return matches
                .into_iter()
                .take(64)
                .map(|name| {
                    (
                        name.to_owned(),
                        Choice::CompleteBranch(name.to_owned()),
                        false,
                    )
                })
                .collect();
        }
        if self.log_filters.menu == Some(Menu::Graph) {
            let options = self.log_filters.filters.graph;
            return vec![
                ("Sort".into(), Choice::Heading, false),
                (
                    "By Commit Date".into(),
                    Choice::Graph(GraphOptions::Date),
                    options == GraphOptions::Date,
                ),
                (
                    "Topologically".into(),
                    Choice::Graph(GraphOptions::Bek),
                    options == GraphOptions::Bek,
                ),
                ("Options".into(), Choice::Heading, false),
                (
                    "First Parent".into(),
                    Choice::Graph(GraphOptions::FirstParent),
                    options == GraphOptions::FirstParent,
                ),
                (
                    "No Merges".into(),
                    Choice::NoMerges,
                    self.log_filters.filters.no_merges,
                ),
            ];
        }
        if self.log_filters.menu == Some(Menu::Text) {
            return vec![
                (
                    "Regex".into(),
                    Choice::Regex,
                    self.log_filters.filters.regex,
                ),
                (
                    "Match Case".into(),
                    Choice::Case,
                    self.log_filters.filters.match_case,
                ),
            ];
        }
        let mut rows = vec![
            (
                "All".into(),
                Choice::All,
                match self.log_filters.menu {
                    Some(Menu::User) => self.log_filters.filters.users.is_empty(),
                    Some(Menu::Date) => {
                        self.log_filters.filters.after.is_none()
                            && self.log_filters.filters.before.is_none()
                    }
                    Some(Menu::Paths) => self.log_filters.filters.paths.is_empty(),
                    _ => self.log_filters.filters.branches.is_empty(),
                },
            ),
            ("Select…".into(), Choice::Select, false),
        ];
        let query = self.log_filters.search.read(cx).text().to_lowercase();
        if self.log_filters.menu == Some(Menu::Date) {
            rows.extend([
                ("Last 24 hours".into(), Choice::Day, false),
                ("Last 7 days".into(), Choice::Week, false),
            ]);
            return rows;
        }
        if self.log_filters.menu == Some(Menu::Paths) {
            rows.push(("Select in Tree…".into(), Choice::PathsTree, false));
            return rows;
        }
        if self.log_filters.menu == Some(Menu::User) {
            if let Some(users) = &self.log_filters.users {
                if users.current.is_some() && "me".contains(&query) {
                    rows.push((
                        "me".into(),
                        Choice::User("*".into()),
                        self.log_filters
                            .filters
                            .users
                            .iter()
                            .any(|value| value == "*"),
                    ));
                }
                if !query.is_empty() {
                    let names: std::collections::BTreeSet<_> = users
                        .authors
                        .iter()
                        .map(|author| author.presentation())
                        .collect();
                    for name in names
                        .into_iter()
                        .filter(|name| name.to_lowercase().contains(&query))
                    {
                        let checked = self.log_filters.filters.users.contains(&name);
                        rows.push((name.clone(), Choice::User(name), checked));
                    }
                }
            }
            return rows;
        }
        let query = query.trim();
        if !query.is_empty() {
            rows.clear();
        }
        let selected = &self.log_filters.filters.branches;
        rows.extend(self.matching_log_branches(query).into_iter().map(|name| {
            (
                name.to_owned(),
                Choice::Branch(name.to_owned()),
                selected.iter().any(|value| value == name),
            )
        }));
        if rows.is_empty() {
            rows.push(("No matching branches".into(), Choice::Heading, false));
        }
        rows
    }

    fn matching_log_branches(&self, query: &str) -> Vec<&str> {
        let names = std::iter::once("HEAD").chain(
            self.nav
                .log_branches()
                .iter()
                .filter(|branch| !branch.tag)
                .map(|branch| branch.name.as_str()),
        );
        if query.is_empty() {
            return names.collect();
        }
        let mut matches: Vec<_> = names
            .filter_map(|name| branch_match_rank(name, query).map(|rank| (rank, name)))
            .collect();
        matches.sort_by_key(|&(rank, _)| rank);
        matches.into_iter().map(|(_, name)| name).collect()
    }

    fn complete_log_branch(&mut self, chosen: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.log_filters.branch_values_open() {
            self.log_filters.values.update(cx, |editor, cx| {
                let range = branch_value_range(&editor.text(), editor.selection_state().caret);
                if let Some(range) = range {
                    editor.replace(range, chosen, cx);
                }
            });
            window.focus(&self.log_filters.values.read(cx).focus);
        } else {
            self.log_filters.search.update(cx, |editor, cx| {
                editor.set_text(chosen.to_owned(), false, cx);
            });
        }
    }

    fn accept_branch_completion(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((_, Choice::Branch(name) | Choice::CompleteBranch(name), _)) = self
            .log_filters
            .choices
            .get(self.log_filters.cursor)
            .cloned()
        else {
            return false;
        };
        self.complete_log_branch(&name, window, cx);
        true
    }

    fn close_log_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.log_filters.menu = None;
        self.log_filters.choices = Arc::new(Vec::new());
        window.focus(&self.focus);
        cx.notify();
    }

    fn accept_log_choice(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            Choice::Select => {
                if self.log_filters.menu == Some(Menu::Date) {
                    self.close_log_filter(window, cx);
                    self.open_log_period(window, cx);
                    return;
                }
                self.log_filters.value_field = match self.log_filters.menu {
                    Some(Menu::User) => Field::User,
                    Some(Menu::Paths) => Field::Paths,
                    _ => Field::Branch,
                };
                let text = match self.log_filters.value_field {
                    Field::Branch => self.log_filters.filters.branches.join("\n"),
                    Field::User => self
                        .log_filters
                        .filters
                        .users
                        .iter()
                        .map(|value| if value == "*" { "me" } else { value })
                        .collect::<Vec<_>>()
                        .join("\n"),
                    Field::Paths => self
                        .log_filters
                        .filters
                        .paths
                        .iter()
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("\n"),
                };
                self.log_filters
                    .values
                    .update(cx, |editor, cx| editor.set_text(text, false, cx));
                self.log_filters.menu = Some(Menu::Values);
                self.log_filters.cursor = 0;
                self.rebuild_log_choices(cx);
                window.focus(&self.log_filters.values.read(cx).focus);
                cx.notify();
                return;
            }
            Choice::All => match self.log_filters.menu {
                Some(Menu::User) => self.log_filters.filters.users.clear(),
                Some(Menu::Paths) => self.log_filters.filters.paths.clear(),
                Some(Menu::Date) => {
                    self.log_filters.filters.after = None;
                    self.log_filters.filters.before = None;
                }
                _ => self.log_filters.filters.branches.clear(),
            },
            Choice::Branch(name) => self.log_filters.filters.branches = vec![name],
            Choice::CompleteBranch(name) => {
                self.complete_log_branch(&name, window, cx);
                return;
            }
            Choice::Regex => self.log_filters.filters.regex = !self.log_filters.filters.regex,
            Choice::Case => {
                self.log_filters.filters.match_case = !self.log_filters.filters.match_case
            }
            Choice::User(name) => self.log_filters.filters.users = vec![name],
            Choice::Day | Choice::Week => {
                let days = if matches!(choice, Choice::Day) { 1 } else { 7 };
                let since = chrono::Local::now()
                    .checked_sub_days(chrono::Days::new(days))
                    .unwrap_or_else(chrono::Local::now);
                self.log_filters.filters.after = Some(since.timestamp());
                self.log_filters.filters.before = None;
            }
            Choice::PathsTree => {
                self.close_log_filter(window, cx);
                self.open_log_paths(window, cx);
                return;
            }
            Choice::Heading => return,
            Choice::Graph(options) => {
                self.log_filters.filters.graph = if options == GraphOptions::FirstParent
                    && self.log_filters.filters.graph == options
                {
                    GraphOptions::Date
                } else {
                    options
                };
            }
            Choice::NoMerges => {
                self.log_filters.filters.no_merges = !self.log_filters.filters.no_merges
            }
        }
        self.close_log_filter(window, cx);
        self.filter_commits(cx);
    }

    fn accept_log_filter(&mut self, _: &Accept, window: &mut Window, cx: &mut Context<Self>) {
        if self.log_filters.menu == Some(Menu::Values) {
            let values = self
                .log_filters
                .values
                .read(cx)
                .text()
                .split(|c| c == '\n' || self.log_filters.value_field != Field::Paths && c == '|')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect();
            let mut filters = self.desired_log_filters(cx);
            let values: Vec<String> = values;
            match self.log_filters.value_field {
                Field::Branch => filters.branches = values,
                Field::User => {
                    filters.users = values
                        .into_iter()
                        .map(|value| if value == "me" { "*".into() } else { value })
                        .collect()
                }
                Field::Paths => {
                    let Some(repo) = &self.repo else {
                        return;
                    };
                    match values
                        .into_iter()
                        .map(|value| repo.log_relative_path(std::path::Path::new(&value)))
                        .collect::<Result<Vec<_>, _>>()
                    {
                        Ok(paths) => filters.paths = paths,
                        Err(error) => {
                            self.report_push_error(error.to_string(), cx);
                            return;
                        }
                    }
                }
            }
            if let Err(error) = filters.validate() {
                self.report_push_error(error.to_string(), cx);
                return;
            }
            self.log_filters.filters = filters;
            self.close_log_filter(window, cx);
            self.filter_commits(cx);
        } else if let Some((_, choice, _)) =
            self.log_choices(cx).get(self.log_filters.cursor).cloned()
        {
            self.accept_log_choice(choice, window, cx);
        }
    }

    fn move_log_filter(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.log_choices(cx).len();
        if count == 0 {
            return;
        }
        for _ in 0..count {
            self.log_filters.cursor =
                (self.log_filters.cursor as isize + delta).rem_euclid(count as isize) as usize;
            if !matches!(
                self.log_filters.choices[self.log_filters.cursor].1,
                Choice::Heading
            ) {
                break;
            }
        }
        self.log_filters
            .scroll
            .scroll_to_item(self.log_filters.cursor, ScrollStrategy::Center);
        cx.notify();
    }

    pub(super) fn log_filter_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(menu) = self.log_filters.menu else {
            return div().into_any_element();
        };
        let choices = self.log_choices(cx);
        let count = choices.len();
        div()
            .id("log-filter-popup")
            .absolute()
            .left(self.log_filters.anchor.x)
            .top(self.log_filters.anchor.y)
            .w(px(if menu == Menu::Values { 350. } else { 280. }))
            .p(px(6.))
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(0x43454a))
            .rounded(px(7.))
            .shadow_lg()
            .occlude()
            .track_focus(&self.log_filters.focus)
            .key_context("LogFilter")
            .capture_action(cx.listener(|this, _: &crate::input::Newline, window, cx| {
                if this.log_filters.menu != Some(Menu::Values) {
                    this.accept_log_filter(&Accept, window, cx);
                    cx.stop_propagation();
                } else if this.log_filters.branch_values_open()
                    && this.accept_branch_completion(window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &crate::input::Indent, window, cx| {
                if (this.log_filters.menu == Some(Menu::Branch)
                    || this.log_filters.branch_values_open())
                    && this.accept_branch_completion(window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &crate::input::Down, _, cx| {
                if this.log_filters.menu != Some(Menu::Values)
                    || !this.log_filters.choices.is_empty()
                {
                    this.move_log_filter(1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &crate::input::Up, _, cx| {
                if this.log_filters.menu != Some(Menu::Values)
                    || !this.log_filters.choices.is_empty()
                {
                    this.move_log_filter(-1, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_log_filter(window, cx)))
            .on_action(
                cx.listener(|this, _: &Cancel, window, cx| this.close_log_filter(window, cx)),
            )
            .on_action(cx.listener(Self::accept_log_filter))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_log_filter(1, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.move_log_filter(-1, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| {
                this.log_filters.cursor = this
                    .log_filters
                    .choices
                    .iter()
                    .position(|(_, choice, _)| !matches!(choice, Choice::Heading))
                    .unwrap_or(0);
                this.log_filters
                    .scroll
                    .scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| {
                this.log_filters.cursor = this
                    .log_filters
                    .choices
                    .iter()
                    .rposition(|(_, choice, _)| !matches!(choice, Choice::Heading))
                    .unwrap_or(0);
                this.log_filters
                    .scroll
                    .scroll_to_item(this.log_filters.cursor, ScrollStrategy::Bottom);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                window.focus(&this.log_filters.search.read(cx).focus)
            }))
            .when(matches!(menu, Menu::Branch | Menu::User), |view| {
                view.child(
                    div()
                        .h(px(30.))
                        .px(px(5.))
                        .mb(px(5.))
                        .border_b_1()
                        .border_color(rgb(BORDER))
                        .child(self.log_filters.search.clone()),
                )
            })
            .when(menu == Menu::Values, |view| {
                view.child(
                    div()
                        .key_context("LogFilterValues")
                        .h(px(130.))
                        .px(px(5.))
                        .child(self.log_filters.values.clone()),
                )
                .child(
                    div()
                        .mt(px(5.))
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(if self.log_filters.branch_values_open() {
                            "Tab completes a branch. Ctrl+Enter applies the filter."
                        } else if self.log_filters.value_field == Field::Paths {
                            "Separate paths with new lines. Press Ctrl+Enter to finish."
                        } else {
                            "Separate values with new lines or |. Press Ctrl+Enter to finish."
                        }),
                )
            })
            .when(menu != Menu::Values || count > 0, |view| {
                view.child(
                    uniform_list(
                        "log-filter-choices",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            let choices = this.log_choices(cx);
                            range
                                .filter_map(|index| {
                                    choices.get(index).cloned().map(|(label, choice, checked)| {
                                        if matches!(choice, Choice::Heading) {
                                            return div()
                                                .w_full()
                                                .h(px(26.))
                                                .px(px(7.))
                                                .flex()
                                                .items_center()
                                                .text_size(px(11.))
                                                .text_color(rgb(MUTED))
                                                .child(label)
                                                .into_any_element();
                                        }
                                        div()
                                            .id(index)
                                            .w_full()
                                            .h(px(26.))
                                            .px(px(7.))
                                            .flex()
                                            .items_center()
                                            .gap(px(7.))
                                            .rounded(px(4.))
                                            .when(index == this.log_filters.cursor, |view| {
                                                view.bg(rgb(SELECTED))
                                            })
                                            .child(div().w(px(16.)).child(if checked {
                                                "✓"
                                            } else {
                                                ""
                                            }))
                                            .child(
                                                div().min_w_0().overflow_hidden().child(
                                                    super::editor_ui::tab_title(label.into()),
                                                ),
                                            )
                                            .on_mouse_move(cx.listener(
                                                move |this, event: &MouseMoveEvent, _, cx| {
                                                    if this.log_filters.pointer
                                                        != Some(event.position)
                                                    {
                                                        this.log_filters.pointer =
                                                            Some(event.position);
                                                        this.log_filters.cursor = index;
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.accept_log_choice(choice.clone(), window, cx)
                                            }))
                                            .into_any_element()
                                    })
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .with_scrollbar(&self.log_filters.scroll)
                    .h(px(
                        (count.min(if menu == Menu::Values { 8 } else { 16 }) as f32 * 26.)
                            .max(26.),
                    )),
                )
            })
            .when(
                menu == Menu::User && self.log_filters.loading_users,
                |view| {
                    view.child(
                        div()
                            .px(px(7.))
                            .py(px(4.))
                            .text_color(rgb(MUTED))
                            .child("Loading…"),
                    )
                },
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{branch_match_rank, branch_value_range};
    use core::prelude::v1::test;

    #[test]
    fn completion_replaces_only_the_current_branch_value() {
        let mut text = "main| -feature/ї-rest \norigin/main".to_owned();
        let caret = text.find("-rest").unwrap();
        let range = branch_value_range(&text, caret).unwrap();
        assert_eq!(&text[range.clone()], "feature/ї-rest");
        text.replace_range(range, "feature/їжа");
        assert_eq!(text, "main| -feature/їжа \norigin/main");
        assert!(branch_value_range("main\n", 5).is_none());
    }

    #[test]
    fn completion_prefers_exact_and_branch_component_prefix_matches() {
        assert_eq!(branch_match_rank("MAIN", "main"), Some(0));
        assert_eq!(branch_match_rank("main-backup", "main"), Some(1));
        assert_eq!(branch_match_rank("origin/main", "main"), Some(2));
        assert_eq!(branch_match_rank("feature/DOMAIN", "main"), Some(3));
        assert_eq!(branch_match_rank("main", "topic"), None);
    }
}
