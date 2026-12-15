use super::*;
use rustgit_client::editor_tab_settings::{
    AfterClose, CloseButton, MAX_TAB_LIMIT, Overflow, Placement, Preferences,
};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
};

actions!(editor_tabs_settings, [Accept, Cancel]);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("EditorTabsSettings")),
        KeyBinding::new("escape", Cancel, Some("EditorTabsSettings")),
    ]);
}

impl Client {
    pub(super) fn configure_editor_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.editors.tab_settings_window
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let parent = crate::modal::native_handle(window);
        let owner = cx.weak_entity();
        let preferences = self.editors.tab_preferences;
        let bounds = Bounds::centered(None, size(px(650.), px(480.)), cx);
        let handle = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(570.), px(440.))),
                titlebar: None,
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Dialog::new(owner, parent, preferences, window, cx)),
        );
        match handle {
            Ok(handle) => self.editors.tab_settings_window = Some(handle),
            Err(error) => self.report_push_error(format!("Cannot open Settings: {error}"), cx),
        }
    }

    pub(super) fn open_tab_names(&self) -> HashMap<&OsStr, Option<&Path>> {
        let mut names = HashMap::new();
        let editors = &self.editors;
        if !editors.tab_preferences.show_directory {
            return names;
        }
        let open: HashSet<_> = editors
            .order
            .iter()
            .copied()
            .chain(editors.groups.open_ids())
            .collect();
        for (id, path) in editors
            .tabs
            .iter()
            .map(|tab| (tab.id, tab.version.path.as_path()))
            .chain(
                editors
                    .revision_tabs
                    .iter()
                    .map(|tab| (tab.id, tab.path.as_path())),
            )
            .chain(
                editors
                    .file_previews
                    .iter()
                    .map(|tab| (tab.id, tab.path.as_path())),
            )
            .chain(
                editors
                    .session
                    .files
                    .iter()
                    .map(|(&id, source)| (id, source.path())),
            )
        {
            if open.contains(&id)
                && let Some(name) = path.file_name()
            {
                let first = names.entry(name).or_insert(Some(path));
                if *first != Some(path) {
                    *first = None;
                }
            }
        }
        names
    }

    pub(super) fn tab_display_title(
        &self,
        path: Option<&Path>,
        title: SharedString,
        names: &HashMap<&OsStr, Option<&Path>>,
    ) -> SharedString {
        let preferences = self.editors.tab_preferences;
        let Some(path) = path else {
            return title;
        };
        let Some(file_name) = path.file_name() else {
            return title;
        };
        let Some(name) = file_name.to_str() else {
            return title;
        };
        let duplicate = names
            .get(file_name)
            .is_some_and(|first| *first != Some(path));
        if preferences.extensions && !duplicate {
            return title;
        }
        let visible = if preferences.extensions {
            name
        } else {
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or(name)
        };
        let qualified = if duplicate {
            path.with_file_name(visible).to_string_lossy().into_owned()
        } else {
            visible.to_owned()
        };
        title.replacen(name, &qualified, 1).into()
    }
}

pub(super) struct Dialog {
    owner: WeakEntity<Client>,
    _ownership: crate::modal::Ownership,
    focus: FocusHandle,
    scroll: ScrollHandle,
    tab_limit: Entity<Editor>,
    saved: Preferences,
    draft: Preferences,
    saving: bool,
    error: Option<String>,
}

impl Dialog {
    fn new(
        owner: WeakEntity<Client>,
        parent: isize,
        saved: Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_window_title("Settings");
        let focus = cx.focus_handle();
        window.focus(&focus);
        let tab_limit = cx.new(|cx| {
            let mut field = Editor::new("", false, cx);
            field.set_text(saved.tab_limit.to_string(), false, cx);
            field
        });
        cx.observe(&tab_limit, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &tab_limit,
            window,
            |dialog, _, _: &crate::input::Submitted, window, cx| {
                dialog.save(true, window, cx);
            },
        )
        .detach();
        let dialog = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            dialog
                .read_with(cx, |dialog, _| !dialog.saving)
                .unwrap_or(true)
        });
        Self {
            owner,
            _ownership: crate::modal::Ownership::attach(window, parent),
            focus,
            scroll: ScrollHandle::new(),
            tab_limit,
            saved,
            draft: saved,
            saving: false,
            error: None,
        }
    }

    fn save(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(limit) = self.tab_limit_value(cx) else {
            self.error = Some(format!("Enter a tab limit from 1 to {MAX_TAB_LIMIT}."));
            cx.notify();
            return;
        };
        self.draft.tab_limit = limit;
        if self.saved == self.draft {
            if close {
                window.remove_window();
            }
            return;
        }
        self.saving = true;
        self.error = None;
        let draft = self.draft;
        let task = cx.background_executor().spawn(async move { draft.save() });
        cx.spawn_in(window, async move |dialog, cx| {
            let result = task.await;
            let _ = dialog.update_in(cx, |dialog, window, cx| {
                dialog.saving = false;
                match result {
                    Ok(()) => {
                        dialog.saved = draft;
                        let _ = dialog.owner.update(cx, |owner, cx| {
                            owner.apply_tab_preferences(draft, cx);
                            cx.notify();
                        });
                        if close {
                            window.remove_window();
                        }
                    }
                    Err(error) => {
                        dialog.error = Some(format!("Cannot save editor tab settings: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel(&self, window: &mut Window) {
        if !self.saving {
            window.remove_window();
        }
    }

    fn choices<T: Copy + PartialEq + 'static>(
        &self,
        caption: &'static str,
        options: [(&'static str, T); 3],
        selected: T,
        apply: fn(&mut Preferences, T),
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .h(px(36.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().w(px(150.)).text_color(rgb(MUTED)).child(caption))
            .children(options.into_iter().map(|(label, value)| {
                button(label)
                    .when(selected == value, |button| button.bg(rgb(0x294169)))
                    .on_click(cx.listener(move |dialog, _, _, cx| {
                        if !dialog.saving {
                            apply(&mut dialog.draft, value);
                            cx.notify();
                        }
                    }))
            }))
    }

    fn toggle(
        &self,
        label: &'static str,
        select: fn(&mut Preferences) -> &mut bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut draft = self.draft;
        div()
            .id(label)
            .h(px(28.))
            .flex()
            .items_center()
            .gap(px(9.))
            .child(checkbox(*select(&mut draft)))
            .child(label)
            .on_click(cx.listener(move |dialog, _, _, cx| {
                if !dialog.saving {
                    let value = select(&mut dialog.draft);
                    *value = !*value;
                    cx.notify();
                }
            }))
    }

    fn tab_limit_value(&self, cx: &App) -> Option<u8> {
        self.tab_limit
            .read(cx)
            .text()
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|limit| (1..=MAX_TAB_LIMIT).contains(limit))
    }

    fn radio(
        &self,
        name: &'static str,
        selected: bool,
        choose: impl Fn(&mut Preferences) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(name)
            .h(px(26.))
            .flex()
            .items_center()
            .gap(px(9.))
            .child(
                div()
                    .size(px(16.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if selected { 0x659bff } else { 0x5b5d63 }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |view| {
                        view.child(div().size(px(8.)).rounded_full().bg(rgb(0x659bff)))
                    }),
            )
            .child(name)
            .on_click(cx.listener(move |dialog, _, _, cx| {
                if !dialog.saving {
                    choose(&mut dialog.draft);
                    cx.notify();
                }
            }))
    }

    fn closing_policy(&self, cx: &mut Context<Self>) -> Div {
        div()
            .mt(px(14.))
            .child(
                div()
                    .mb(px(6.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Closing Policy"),
            )
            .child(
                div()
                    .h(px(32.))
                    .mb(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child("Tab limit:")
                    .child(
                        div()
                            .h(px(27.))
                            .w(px(54.))
                            .px(px(6.))
                            .border_1()
                            .border_color(rgb(0x40434a))
                            .rounded(px(4.))
                            .child(self.tab_limit.clone()),
                    ),
            )
            .child(div().mb(px(4.)).child("When tabs exceed the limit:"))
            .children(
                [
                    (Overflow::Unchanged, "Close unchanged"),
                    (Overflow::Unused, "Close unused"),
                ]
                .into_iter()
                .map(|(mode, name)| {
                    self.radio(
                        name,
                        self.draft.overflow == mode,
                        move |draft| draft.overflow = mode,
                        cx,
                    )
                }),
            )
            .child(
                div()
                    .mt(px(8.))
                    .mb(px(4.))
                    .child("When the current tab is closed, activate:"),
            )
            .children(
                [
                    (AfterClose::Left, "The tab on the left"),
                    (AfterClose::Right, "The tab on the right"),
                    (AfterClose::Recent, "Most recently opened tab"),
                ]
                .into_iter()
                .map(|(mode, name)| {
                    self.radio(
                        name,
                        self.draft.after_close == mode,
                        move |draft| draft.after_close = mode,
                        cx,
                    )
                }),
            )
    }
}

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut draft = self.draft;
        let limit = self.tab_limit_value(cx);
        draft.tab_limit = limit.unwrap_or(0);
        div()
            .id("editor-tabs-settings")
            .track_focus(&self.focus)
            .key_context("EditorTabsSettings")
            .on_action(cx.listener(|this, _: &Accept, window, cx| this.save(true, window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, _| this.cancel(window)))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .child(
                div()
                    .relative()
                    .h(px(42.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .child(crate::modal::drag_region())
                    .child("Settings")
                    .child(div().flex_1())
                    .child(
                        tool("close", "Close Settings")
                            .on_click(cx.listener(|this, _, window, _| this.cancel(window))),
                    ),
            )
            .child(
                crate::scrollbar::viewport(
                    div()
                        .size_full()
                        .min_h_0()
                        .id("editor-tabs-appearance")
                        .overflow_y_scroll()
                        .bg(rgb(PANEL))
                        .p(px(20.))
                        .child(
                            div()
                                .mb(px(14.))
                                .text_color(rgb(MUTED))
                                .child("Editor | General | Editor Tabs"),
                        )
                        .child(
                            div()
                                .mb(px(8.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Tab Appearance"),
                        )
                        .child(self.choices(
                            "Tab placement",
                            [
                                ("Top", Placement::Top),
                                ("Bottom", Placement::Bottom),
                                ("None", Placement::Hidden),
                            ],
                            self.draft.placement,
                            |draft, value| draft.placement = value,
                            cx,
                        ))
                        .child(self.toggle(
                            "Show pinned tabs in a separate row",
                            |draft| &mut draft.pinned_row,
                            cx,
                        ))
                        .child(self.toggle("Show file icon", |draft| &mut draft.icons, cx))
                        .child(self.toggle(
                            "Show file extension",
                            |draft| &mut draft.extensions,
                            cx,
                        ))
                        .child(self.toggle(
                            "Show directory for non-unique filenames",
                            |draft| &mut draft.show_directory,
                            cx,
                        ))
                        .child(self.toggle(
                            "Mark modified tabs",
                            |draft| &mut draft.mark_modified,
                            cx,
                        ))
                        .child(self.toggle("Show tab tooltips", |draft| &mut draft.tooltips, cx))
                        .child(self.choices(
                            "Close button position",
                            [
                                ("Left", CloseButton::Left),
                                ("Right", CloseButton::Right),
                                ("Hide", CloseButton::Hidden),
                            ],
                            self.draft.close_button,
                            |draft, value| draft.close_button = value,
                            cx,
                        ))
                        .child(self.closing_policy(cx)),
                    &self.scroll,
                    "editor-tabs-settings-scrollbar",
                    Axis::Vertical,
                )
                .flex_1(),
            )
            .when_some(self.error.clone(), |view, error| {
                view.child(div().px(px(16.)).text_color(rgb(0xf28888)).child(error))
            })
            .child(
                div()
                    .h(px(54.))
                    .px(px(16.))
                    .gap(px(8.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        button("OK").bg(rgb(0x356bd3)).on_click(
                            cx.listener(|this, _, window, cx| this.save(true, window, cx)),
                        ),
                    )
                    .child(
                        button("Cancel")
                            .on_click(cx.listener(|this, _, window, _| this.cancel(window))),
                    )
                    .child(
                        button("Apply")
                            .when(self.saving || self.saved == draft, |button| {
                                button.text_color(rgb(MUTED))
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save(false, window, cx)),
                            ),
                    ),
            )
    }
}
