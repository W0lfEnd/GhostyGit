use super::*;
use crate::modal::{Ownership, native_handle};
use chrono::{Datelike, Days, Local, NaiveDate, TimeZone};

actions!(
    log_period,
    [
        Accept,
        Cancel,
        Next,
        Previous,
        Activate,
        Left,
        Right,
        Up,
        Down,
        PreviousMonth,
        NextMonth
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("LogPeriod")),
        KeyBinding::new("ctrl-enter", Accept, Some("LogPeriod")),
        KeyBinding::new("escape", Cancel, Some("LogPeriod")),
        KeyBinding::new("tab", Next, Some("LogPeriod")),
        KeyBinding::new("shift-tab", Previous, Some("LogPeriod")),
        KeyBinding::new("space", Activate, Some("LogPeriod")),
        KeyBinding::new("enter", Accept, Some("LogCalendar")),
        KeyBinding::new("escape", Cancel, Some("LogCalendar")),
        KeyBinding::new("left", Left, Some("LogCalendar")),
        KeyBinding::new("right", Right, Some("LogCalendar")),
        KeyBinding::new("up", Up, Some("LogCalendar")),
        KeyBinding::new("down", Down, Some("LogCalendar")),
        KeyBinding::new("pageup", PreviousMonth, Some("LogCalendar")),
        KeyBinding::new("pagedown", NextMonth, Some("LogCalendar")),
    ]);
}

impl Client {
    pub(super) fn open_log_period(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.log_period.is_some() {
            return;
        }
        let owner = window
            .window_handle()
            .downcast::<Client>()
            .expect("the main window");
        let values = [
            self.log_filters.filters.after,
            self.log_filters.filters.before,
        ];
        let parent = native_handle(window);
        let dimensions = size(px(650.), px(195.));
        let bounds = Bounds::new(
            window.bounds().center() - point(dimensions.width / 2., dimensions.height / 2.),
            dimensions,
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Select Period".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_minimizable: false,
                is_resizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| LogPeriod::new(owner, values, parent, window, cx)),
        ) {
            Ok(dialog) => self.log_period = Some(dialog),
            Err(error) => self.report_push_error(format!("Cannot open Select Period: {error}"), cx),
        }
    }
}

pub(super) struct LogPeriod {
    ownership: Option<Ownership>,
    owner: WindowHandle<Client>,
    focus: FocusHandle,
    controls: [FocusHandle; 6],
    fields: [Entity<Editor>; 2],
    bases: [i64; 2],
    initial: [String; 2],
    enabled: [bool; 2],
    result: Option<[Option<i64>; 2]>,
    error: Option<String>,
    calendar: Option<WindowHandle<Calendar>>,
}
impl LogPeriod {
    fn new(
        owner: WindowHandle<Client>,
        values: [Option<i64>; 2],
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = Local::now().timestamp();
        let bases = values.map(|value| value.unwrap_or(now));
        let initial = bases.map(|value| {
            Local
                .timestamp_opt(value, 0)
                .single()
                .expect("valid date")
                .format("%d/%m/%Y")
                .to_string()
        });
        let fields = std::array::from_fn(|index| {
            cx.new(|cx| {
                let mut editor = Editor::new("DD/MM/YYYY", false, cx);
                editor.set_text(initial[index].clone(), false, cx);
                editor.set_read_only(values[index].is_none());
                editor
            })
        });
        let controls = std::array::from_fn(|_| cx.focus_handle());
        window.focus(&controls[0]);
        for field in &fields {
            cx.observe(field, |_, _, cx| cx.notify()).detach();
        }
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let calendar = this.calendar.take();
            let owner = this.owner;
            let result = this.result;
            cx.defer(move |cx| {
                if let Some(calendar) = calendar {
                    let _ = calendar.update(cx, |_, window, _| window.remove_window());
                }
                let _ = owner.update(cx, |client, window, cx| {
                    client.log_period = None;
                    window.activate_window();
                    window.focus(&client.focus);
                    if let Some([after, before]) = result {
                        client.log_filters.filters.after = after;
                        client.log_filters.filters.before = before;
                        client.filter_commits(cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            focus: cx.focus_handle(),
            controls,
            fields,
            bases,
            initial,
            enabled: values.map(|value| value.is_some()),
            result: None,
            error: None,
            calendar: None,
        }
    }
    fn toggle(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.enabled[index] = !self.enabled[index];
        self.fields[index].update(cx, |field, _| field.set_read_only(!self.enabled[index]));
        window.focus(&self.controls[index]);
        self.error = None;
        cx.notify();
    }
    fn accept(&mut self, _: &Accept, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls[5].is_focused(window) || !self.enabled.iter().any(|value| *value) {
            window.remove_window();
            return;
        }
        let mut values = [None, None];
        for (index, value) in values.iter_mut().enumerate() {
            if !self.enabled[index] {
                continue;
            }
            let field_text = self.fields[index].read(cx).snapshot();
            let text = field_text.trim();
            if text == self.initial[index] {
                *value = Some(self.bases[index]);
                continue;
            }
            let date = NaiveDate::parse_from_str(text, "%d/%m/%Y")
                .ok()
                .and_then(|date| date.and_hms_opt(0, 0, 0))
                .and_then(|date| Local.from_local_datetime(&date).earliest());
            let Some(date) = date else {
                self.error = Some(
                    if index == 0 {
                        "Date After must be a valid date"
                    } else {
                        "Date Before must be a valid date"
                    }
                    .into(),
                );
                window.focus(&self.fields[index].read(cx).focus);
                cx.notify();
                return;
            };
            *value = Some(date.timestamp());
        }
        if values[0]
            .zip(values[1])
            .is_some_and(|(after, before)| after > before)
        {
            self.error = Some("Date After must not be later than Date Before.".into());
            cx.notify();
            return;
        }
        self.result = Some(values);
        window.remove_window();
    }
    fn traverse(&self, delta: isize, window: &mut Window, cx: &App) {
        let mut controls = Vec::new();
        for index in 0..2 {
            controls.push(self.controls[index].clone());
            if self.enabled[index] {
                controls.push(self.fields[index].read(cx).focus.clone());
                controls.push(self.controls[index + 2].clone());
            }
        }
        controls.extend_from_slice(&self.controls[4..]);
        let index = controls
            .iter()
            .position(|control| control.is_focused(window))
            .unwrap_or(0);
        window.focus(
            &controls[(index as isize + delta).rem_euclid(controls.len() as isize) as usize],
        );
    }
    fn open_calendar(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled[index] || self.calendar.is_some() {
            return;
        }
        let owner = window
            .window_handle()
            .downcast::<LogPeriod>()
            .expect("the period window");
        let parent = native_handle(window);
        let selected =
            NaiveDate::parse_from_str(self.fields[index].read(cx).text().trim(), "%d/%m/%Y")
                .unwrap_or_else(|_| Local::now().date_naive());
        let position =
            window.bounds().origin + point(px(if index == 0 { 90. } else { 390. }), px(99.));
        let bounds = Bounds::new(position, size(px(280.), px(270.)));
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                kind: WindowKind::PopUp,
                is_minimizable: false,
                is_resizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Calendar::new(owner, index, selected, parent, window, cx)),
        ) {
            Ok(calendar) => self.calendar = Some(calendar),
            Err(error) => {
                self.error = Some(format!("Cannot open the calendar: {error}"));
                cx.notify();
            }
        }
    }
}

impl Render for LogPeriod {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("log-period")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .p(px(20.))
            .gap(px(18.))
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("LogPeriod")
            .child(crate::modal::drag_region())
            .capture_action(cx.listener(|this, _: &crate::input::Newline, window, cx| {
                this.accept(&Accept, window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(Self::accept))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Next, window, cx| this.traverse(1, window, cx)))
            .on_action(cx.listener(|this, _: &Previous, window, cx| this.traverse(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Activate, window, cx| {
                if let Some(index) = this
                    .controls
                    .iter()
                    .position(|control| control.is_focused(window))
                {
                    match index {
                        0 | 1 => this.toggle(index, window, cx),
                        2 | 3 => this.open_calendar(index - 2, window, cx),
                        _ => this.accept(&Accept, window, cx),
                    }
                } else {
                    cx.propagate();
                }
            }))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Select Period"),
            )
            .child(div().flex().gap(px(20.)).children((0..2).map(|index| {
                div()
                    .id(("period-date", index))
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(("period-check", index))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .track_focus(&self.controls[index])
                            .when(self.controls[index].is_focused(window), |view| {
                                view.border_1().border_color(rgb(0x548af7))
                            })
                            .child(checkbox(self.enabled[index]))
                            .child(if index == 0 { "After" } else { "Before" })
                            .on_click(cx.listener(move |this, event, window, cx| {
                                if matches!(event, ClickEvent::Mouse(_)) {
                                    this.toggle(index, window, cx)
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(28.))
                            .px(px(5.))
                            .border_1()
                            .border_color(rgb(0x40434a))
                            .when(!self.enabled[index], |view| view.opacity(0.45))
                            .child(self.fields[index].clone()),
                    )
                    .child(
                        button("▾")
                            .track_focus(&self.controls[index + 2])
                            .when(!self.enabled[index], |view| view.opacity(0.45))
                            .on_click(cx.listener(move |this, event, window, cx| {
                                if matches!(event, ClickEvent::Mouse(_)) {
                                    this.open_calendar(index, window, cx)
                                }
                            })),
                    )
            })))
            .child(
                div()
                    .flex_1()
                    .text_color(rgb(0xf57e84))
                    .child(self.error.clone().unwrap_or_default()),
            )
            .child(
                div().flex().justify_end().gap(px(8.)).children(
                    [("OK", 4), ("Cancel", 5)]
                        .into_iter()
                        .map(|(label, index)| {
                            button(label)
                                .track_focus(&self.controls[index])
                                .when(index == 4, |view| view.bg(rgb(0x2f5eb9)))
                                .when(self.controls[index].is_focused(window), |view| {
                                    view.border_color(rgb(0x548af7))
                                })
                                .on_click(cx.listener(move |this, event, window, cx| {
                                    if matches!(event, ClickEvent::Mouse(_)) {
                                        if index == 4 {
                                            this.accept(&Accept, window, cx)
                                        } else {
                                            window.remove_window()
                                        }
                                    }
                                }))
                        }),
                ),
            )
    }
}

struct Calendar {
    ownership: Option<Ownership>,
    owner: WindowHandle<LogPeriod>,
    index: usize,
    focus: FocusHandle,
    selected: NaiveDate,
    month: NaiveDate,
    result: Option<NaiveDate>,
    restore: bool,
}
impl Calendar {
    fn new(
        owner: WindowHandle<LogPeriod>,
        index: usize,
        selected: NaiveDate,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.restore = false;
                window.remove_window();
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner;
            let index = this.index;
            let result = this.result;
            let restore = this.restore;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |period, window, cx| {
                    period.calendar = None;
                    if let Some(date) = result {
                        period.fields[index].update(cx, |editor, cx| {
                            editor.set_text(date.format("%d/%m/%Y").to_string(), false, cx)
                        });
                    }
                    if restore {
                        window.activate_window();
                        window.focus(&period.fields[index].read(cx).focus);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Self {
            ownership: Some(Ownership::popup(window, parent)),
            owner,
            index,
            focus,
            selected,
            month: selected.with_day(1).expect("first day"),
            result: None,
            restore: true,
        }
    }
    fn shift(&mut self, days: i64, cx: &mut Context<Self>) {
        let date = if days >= 0 {
            self.selected.checked_add_days(Days::new(days as u64))
        } else {
            self.selected.checked_sub_days(Days::new((-days) as u64))
        };
        if let Some(date) = date {
            self.selected = date;
            self.month = date.with_day(1).expect("first day");
            cx.notify();
        }
    }
    fn month(&mut self, delta: i32, cx: &mut Context<Self>) {
        let next = if delta > 0 {
            self.selected.checked_add_months(chrono::Months::new(1))
        } else {
            self.selected.checked_sub_months(chrono::Months::new(1))
        };
        if let Some(next) = next {
            self.month = next.with_day(1).expect("first day");
            self.selected = next;
            cx.notify();
        }
    }
}
impl Render for Calendar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let first = self
            .month
            .checked_sub_days(Days::new(self.month.weekday().num_days_from_sunday() as u64))
            .unwrap_or(self.month);
        div()
            .id("period-calendar")
            .size_full()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .bg(rgb(CHROME))
            .text_color(rgb(TEXT))
            .font_family("Inter")
            .text_size(px(12.))
            .border_1()
            .border_color(rgb(0x50535a))
            .track_focus(&self.focus)
            .key_context("LogCalendar")
            .on_action(cx.listener(|this, _: &Accept, window, _| {
                this.result = Some(this.selected);
                window.remove_window();
            }))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &Left, _, cx| this.shift(-1, cx)))
            .on_action(cx.listener(|this, _: &Right, _, cx| this.shift(1, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.shift(-7, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.shift(7, cx)))
            .on_action(cx.listener(|this, _: &PreviousMonth, _, cx| this.month(-1, cx)))
            .on_action(cx.listener(|this, _: &NextMonth, _, cx| this.month(1, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(button("‹").on_click(cx.listener(|this, _, _, cx| this.month(-1, cx))))
                    .child(self.month.format("%B %Y").to_string())
                    .child(button("›").on_click(cx.listener(|this, _, _, cx| this.month(1, cx)))),
            )
            .child(
                div()
                    .flex()
                    .children(["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].map(|day| {
                        div()
                            .flex_1()
                            .text_center()
                            .text_color(rgb(MUTED))
                            .child(day)
                    })),
            )
            .children((0..6).map(|week| {
                div().flex().children((0..7).map(|day| {
                    let date = first
                        .checked_add_days(Days::new(week * 7 + day))
                        .unwrap_or(first);
                    div()
                        .id(("day", (week * 7 + day) as usize))
                        .flex_1()
                        .h(px(29.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .when(date.month() != self.month.month(), |view| {
                            view.text_color(rgb(MUTED))
                        })
                        .when(date == self.selected, |view| view.bg(rgb(SELECTED)))
                        .hover(|view| view.bg(rgb(0x393b40)))
                        .child(date.day().to_string())
                        .on_click(cx.listener(move |this, _, window, _| {
                            this.result = Some(date);
                            window.remove_window();
                        }))
                }))
            }))
    }
}
