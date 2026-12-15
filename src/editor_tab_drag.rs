use super::*;
use std::cell::RefCell;

#[derive(Clone, Default)]
pub(super) struct Routes(Rc<RefCell<RouteState>>);

#[derive(Default)]
struct RouteState {
    active: Option<TabTarget>,
    width: Pixels,
    hint: Option<(u64, Zone, AnyWindowHandle)>,
    surfaces: BTreeMap<u64, Strip>,
}

impl RouteState {
    fn set_hint(
        &mut self,
        hint: Option<(u64, Zone, AnyWindowHandle)>,
        source: AnyWindowHandle,
        cx: &mut App,
    ) {
        if self.hint == hint {
            return;
        }
        let previous = std::mem::replace(&mut self.hint, hint).map(|entry| entry.2);
        let next = hint.map(|entry| entry.2);
        for handle in previous
            .into_iter()
            .chain(next.filter(|next| Some(*next) != previous))
            .filter(|handle| *handle != source)
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.refresh());
            });
        }
    }
}

struct Strip {
    surface: Surface,
    slots: Vec<(TabRow, StripItem, Bounds<Pixels>)>,
    rows: [Option<Bounds<Pixels>>; 3],
    scroll: ScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui::editor_ui) enum TabRow {
    All,
    Pinned,
    Regular,
}

impl TabRow {
    const ALL: [Self; 3] = [Self::All, Self::Pinned, Self::Regular];

    fn index(self) -> usize {
        self as usize
    }

    pub(in crate::ui::editor_ui) fn contains(self, pinned: bool) -> bool {
        self == Self::All || (self == Self::Pinned) == pinned
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui::editor_ui) enum StripItem {
    Tab(u64),
    Placeholder(Option<u64>),
}

pub(in crate::ui::editor_ui) struct StripPlan {
    hidden: Option<u64>,
    slot: Option<Option<u64>>,
}

impl StripPlan {
    pub(in crate::ui::editor_ui) fn items<T>(
        self,
        ids: impl Iterator<Item = (u64, T)>,
    ) -> impl Iterator<Item = (StripItem, Option<T>)> {
        ids.filter(move |(id, _)| Some(*id) != self.hidden)
            .flat_map(move |(id, value)| {
                [
                    (self.slot == Some(Some(id)))
                        .then_some((StripItem::Placeholder(Some(id)), None)),
                    Some((StripItem::Tab(id), Some(value))),
                ]
                .into_iter()
                .flatten()
            })
            .chain((self.slot == Some(None)).then_some((StripItem::Placeholder(None), None)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zone {
    Strip(TabRow, Option<u64>),
    Content(Side),
}

#[derive(Clone, Copy)]
struct Surface {
    window: AnyWindowHandle,
    native: isize,
    scale: f32,
    strip: Bounds<Pixels>,
    content: Option<Bounds<Pixels>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
    Top,
    Bottom,
    Center,
}

impl Side {
    pub(super) fn vertical(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    pub(super) fn leading(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }

    fn at(surface: Bounds<Pixels>, cursor: Point<Pixels>) -> Self {
        let x = (cursor.x - surface.left()) / surface.size.width;
        let y = (cursor.y - surface.top()) / surface.size.height;
        let (inset_x, inset_y) = (x.min(1. - x), y.min(1. - y));
        // The Rebased edge zones are trapezoids that meet at the diagonals.
        if inset_x <= 0.2 && inset_x <= inset_y {
            if x < 0.5 { Self::Left } else { Self::Right }
        } else if inset_y <= 0.2 {
            if y < 0.5 { Self::Top } else { Self::Bottom }
        } else {
            Self::Center
        }
    }

    fn hint(self, mut content: Bounds<Pixels>) -> Bounds<Pixels> {
        match self {
            Self::Left | Self::Right => {
                content.size.width /= 2.;
                if self == Self::Right {
                    content.origin.x += content.size.width;
                }
            }
            Self::Top | Self::Bottom => {
                content.size.height /= 2.;
                if self == Self::Bottom {
                    content.origin.y += content.size.height;
                }
            }
            Self::Center => {}
        }
        content
    }
}

impl Surface {
    fn content_side(self, cursor: Point<Pixels>) -> Option<Side> {
        let content = self.content.filter(|body| body.contains(&cursor))?;
        let top = content.top().min(self.strip.top());
        let bottom = content.bottom().max(self.strip.bottom());
        let pane = Bounds::new(
            point(content.left(), top),
            size(content.size.width, bottom - top),
        );
        Some(Side::at(pane, cursor))
    }
}

impl Strip {
    fn scroll_tabs(&mut self, delta: Pixels) -> bool {
        let mut offset = self.scroll.offset();
        let next = (offset.x + delta).clamp(-self.scroll.max_offset().width, px(0.));
        let movement = next - offset.x;
        if movement == px(0.) {
            return false;
        }
        offset.x = next;
        self.scroll.set_offset(offset);
        for (row, _, slot) in &mut self.slots {
            if *row != TabRow::Pinned {
                slot.origin.x += movement;
            }
        }
        true
    }

    fn zone(&self, cursor: Point<Pixels>, omit: Option<u64>) -> Option<Zone> {
        let tolerance = px(15.);
        let row_at_cursor = TabRow::ALL
            .into_iter()
            .filter_map(|row| {
                let bounds = self.rows[row.index()]?;
                let label = self
                    .slots
                    .iter()
                    .find_map(|(target_row, _, label)| (*target_row == row).then_some(*label))
                    .unwrap_or(bounds);
                ((bounds.left()..bounds.right()).contains(&cursor.x)
                    && (label.top() - tolerance..label.bottom() + tolerance).contains(&cursor.y))
                .then(|| (row, bounds, (f32::from(cursor.y - bounds.center().y)).abs()))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((row, view, _)) = row_at_cursor {
            for &(target_row, item, bounds) in &self.slots {
                if target_row != row {
                    continue;
                }
                if bounds.right() <= view.left() || bounds.left() >= view.right() {
                    continue;
                }
                match item {
                    StripItem::Placeholder(before)
                        if (bounds.left()..bounds.right()).contains(&cursor.x) =>
                    {
                        return Some(Zone::Strip(row, before));
                    }
                    StripItem::Tab(id) if omit != Some(id) && cursor.x < bounds.center().x => {
                        return Some(Zone::Strip(row, Some(id)));
                    }
                    _ => {}
                }
            }
            // Preserve the next off-screen slot when a label is clipped by the viewport.
            let next = self
                .slots
                .iter()
                .find_map(|&(target_row, item, bounds)| match item {
                    StripItem::Tab(id)
                        if row == target_row
                            && bounds.left() >= view.right()
                            && omit != Some(id) =>
                    {
                        Some(id)
                    }
                    _ => None,
                });
            return Some(Zone::Strip(row, next));
        }
        self.surface.content_side(cursor).map(Zone::Content)
    }
}

impl Routes {
    pub(super) fn remove(&self, group: u64) {
        self.0.borrow_mut().surfaces.remove(&group);
    }

    pub(super) fn main_native_handle(&self) -> isize {
        self.0
            .borrow()
            .surfaces
            .get(&PRIMARY)
            .map_or(0, |strip| strip.surface.native)
    }
}

impl Client {
    pub(in crate::ui::editor_ui) fn tab_strip_plan(
        &self,
        group: u64,
        row: TabRow,
        cx: &App,
    ) -> StripPlan {
        let state = self.editors.groups.drag_routes.0.borrow();
        let hint = state.hint.filter(|_| cx.has_active_drag());
        let hidden = state
            .active
            .filter(|target| hint.is_some() && target.group() == group)
            .map(|target| target.file_id().unwrap_or(0));
        let slot = match hint {
            Some((destination, Zone::Strip(target_row, before), _))
                if destination == group
                    && target_row == row
                    && state.active.is_some_and(|target| {
                        target.group() == group || self.can_split_tab(target)
                    }) =>
            {
                let (before, _) =
                    self.tab_row_slot(state.active.expect("active tab drag"), group, row, before);
                Some(before.filter(|&id| row.contains(self.tab_pinned(tab_target(group, id)))))
            }
            _ => None,
        };
        StripPlan { hidden, slot }
    }

    pub(in crate::ui::editor_ui) fn measure_tab_slot(
        &self,
        group: u64,
        row: TabRow,
        item: StripItem,
    ) -> impl IntoElement {
        let routes = self.editors.groups.drag_routes.clone();
        canvas(
            |_, _, _| (),
            move |area, (), _, _| {
                if let Some(strip) = routes.0.borrow_mut().surfaces.get_mut(&group) {
                    strip.slots.push((row, item, area));
                }
            },
        )
        .absolute()
        .inset_0()
    }

    pub(in crate::ui::editor_ui) fn tab_drop_placeholder(
        &self,
        group: u64,
        row: TabRow,
        before: Option<u64>,
    ) -> editor_tab_strip::Slot {
        editor_tab_strip::Slot {
            view: div()
                .id("tab-drop-placeholder")
                .relative()
                .rounded(px(5.))
                .bg(rgb(0x404a57))
                .child(self.measure_tab_slot(group, row, StripItem::Placeholder(before))),
            label: None,
            width: self.editors.groups.drag_routes.0.borrow().width,
        }
    }

    pub(in crate::ui::editor_ui) fn measure_tab_row(
        &self,
        group: u64,
        row: TabRow,
    ) -> impl IntoElement {
        let routes = self.editors.groups.drag_routes.clone();
        canvas(
            |_, _, _| (),
            move |area, (), window, _| {
                if let Some(strip) = routes.0.borrow_mut().surfaces.get_mut(&group) {
                    strip.rows[row.index()] = Some(area);
                }
                if row == TabRow::Pinned {
                    let routes = routes.clone();
                    window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble
                            || cx.has_active_drag()
                            || !area.contains(&event.position)
                        {
                            return;
                        }
                        let delta = event.delta.pixel_delta(px(20.));
                        let delta = if delta.x == px(0.) { delta.y } else { delta.x };
                        if let Some(strip) = routes.0.borrow_mut().surfaces.get_mut(&group)
                            && strip.rows[TabRow::Regular.index()].is_some()
                            && strip.scroll_tabs(delta)
                        {
                            window.refresh();
                            cx.stop_propagation();
                        }
                    });
                }
            },
        )
        .absolute()
        .inset_0()
    }

    pub(in crate::ui::editor_ui) fn editor_tab_drag_start(
        &self,
    ) -> impl Fn(&DraggedTab, Point<Pixels>, &mut Window, &mut App) -> Entity<DraggedTab> + 'static
    {
        let routes = self.editors.groups.drag_routes.clone();
        move |drag, _, window, cx| {
            let target = if drag.group == PRIMARY {
                TabTarget::Editor(drag.id)
            } else {
                TabTarget::Group(drag.group, drag.id)
            };
            let mut state = routes.0.borrow_mut();
            let width = state.surfaces.get(&drag.group).and_then(|strip| {
                strip.slots.iter().find_map(|(_, item, bounds)| {
                    matches!(item, StripItem::Tab(id) if *id == drag.id)
                        .then_some(bounds.size.width)
                })
            });
            state.active = Some(target);
            state.width = width.unwrap_or(px(120.));
            let hint = state.surfaces.get(&drag.group).and_then(|strip| {
                drop_hint(&state, target, strip.surface, window.mouse_position())
            });
            state.set_hint(hint, window.window_handle(), cx);
            cx.new(|_| drag.clone())
        }
    }

    pub(in crate::ui) fn editor_tab_drop_surface(
        &self,
        group: u64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let routes = self.editors.groups.drag_routes.clone();
        let owner = cx.weak_entity();
        let scroll = if group == PRIMARY {
            self.editors.tab_scroll.clone()
        } else {
            self.editors.groups.panes[&group].scroll.clone()
        };
        canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let native = crate::modal::native_handle(window);
                if native == 0 {
                    return;
                }
                let surface = Surface {
                    window: window.window_handle(),
                    native,
                    scale: window.scale_factor(),
                    strip: bounds,
                    content: None,
                };
                let mut state = routes.0.borrow_mut();
                let strip = state.surfaces.entry(group).or_insert_with(|| Strip {
                    surface,
                    slots: Vec::new(),
                    rows: [None; 3],
                    scroll: scroll.clone(),
                });
                strip.surface = surface;
                strip.slots.clear();
                strip.rows.fill(None);
                drop(state);
                let move_routes = routes.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || !cx.has_active_drag() {
                        return;
                    }
                    let mut state = move_routes.0.borrow_mut();
                    let Some(target) = state.active.filter(|target| target.group() == group) else {
                        return;
                    };
                    let hint = drop_hint(&state, target, surface, event.position);
                    state.set_hint(hint, surface.window, cx);
                });
                let wheel_routes = routes.clone();
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !cx.has_active_drag() {
                        return;
                    }
                    let mut state = wheel_routes.0.borrow_mut();
                    let Some(target) = state.active.filter(|target| target.group() == group) else {
                        return;
                    };
                    let Some((destination, Zone::Strip(_, _), handle)) =
                        drop_hint(&state, target, surface, event.position)
                    else {
                        return;
                    };
                    let delta = event.delta.pixel_delta(px(20.));
                    let delta = if delta.x == px(0.) { delta.y } else { delta.x };
                    if state
                        .surfaces
                        .get_mut(&destination)
                        .is_some_and(|strip| strip.scroll_tabs(delta))
                    {
                        let hint = drop_hint(&state, target, surface, event.position);
                        state.set_hint(hint, surface.window, cx);
                        if handle == surface.window {
                            window.refresh();
                        } else {
                            cx.defer(move |cx| {
                                let _ = handle.update(cx, |_, window, _| window.refresh());
                            });
                        }
                    }
                    cx.stop_propagation();
                });
                let routes = routes.clone();
                let owner = owner.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture
                        || event.button != MouseButton::Left
                        || !cx.has_active_drag()
                    {
                        return;
                    }
                    let mut state = routes.0.borrow_mut();
                    let Some(target) = state.active.filter(|target| target.group() == group) else {
                        return;
                    };
                    state.active = None;
                    state.set_hint(None, surface.window, cx);
                    let Some(destination) =
                        drag_destination(&state, target, surface, event.position)
                    else {
                        return;
                    };
                    if target.file_id().is_none()
                        && !matches!(
                            destination,
                            Destination::Editor(
                                PRIMARY,
                                Zone::Strip(TabRow::All | TabRow::Regular, _),
                                _
                            )
                        )
                    {
                        return;
                    }
                    drop(state);
                    let owner = owner.clone();
                    cx.stop_propagation();
                    cx.defer(move |cx| match destination {
                        Destination::Editor(group, zone, handle) => {
                            let _ = handle.update(cx, |_, window, cx| {
                                if handle != surface.window {
                                    window.activate_window();
                                }
                                let _ = owner.update(cx, |owner, cx| match zone {
                                    Zone::Content(side) => owner.drop_editor_tab_in_content(
                                        target, group, side, window, cx,
                                    ),
                                    Zone::Strip(row, before) => owner.drop_into_tab_strip(
                                        target, group, row, before, window, cx,
                                    ),
                                });
                            });
                        }
                        Destination::Outside => {
                            let _ = owner.update(cx, |owner, cx| {
                                owner.open_tab_in_new_window(target, true, cx)
                            });
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0()
    }

    pub(in crate::ui) fn editor_tab_content_drop_surface(
        &self,
        group: u64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let routes = self.editors.groups.drag_routes.clone();
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |content, (), window, cx| {
                let mut state = routes.0.borrow_mut();
                let Some(strip) = state.surfaces.get_mut(&group) else {
                    return;
                };
                strip.surface.content = Some(content);
                let surface = strip.surface;
                let Some(target) = state.active.filter(|_| cx.has_active_drag()) else {
                    return;
                };
                let side = if let Some((destination, zone, handle)) = state.hint {
                    match zone {
                        Zone::Content(side) if destination == group && handle == surface.window => {
                            Some(side)
                        }
                        _ => None,
                    }
                } else if state
                    .surfaces
                    .get(&target.group())
                    .is_some_and(|source| source.surface.window == surface.window)
                {
                    surface.content_side(window.mouse_position())
                } else {
                    None
                };
                drop(state);
                if let Some(side) = side
                    && let Ok(Some(side)) = owner.read_with(cx, |client, _| {
                        client.accepted_drop_side(target, group, side)
                    })
                {
                    window.paint_quad(fill(side.hint(content), rgb(0x404a57)));
                }
            },
        )
        .absolute()
        .inset_0()
    }

    fn accepted_drop_side(&self, target: TabTarget, group: u64, side: Side) -> Option<Side> {
        if !self.can_split_tab(target) {
            return None;
        }
        let same_group = target.group() == group;
        (!same_group || side != Side::Center && self.can_move_split_tab(target)).then_some(side)
    }

    fn drop_editor_tab_in_content(
        &mut self,
        target: TabTarget,
        group: u64,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.accepted_drop_side(target, group, side) {
            Some(Side::Center) => self.transfer_group_tab(target, group, None, true, window, cx),
            Some(side) => self.split_editor_at(target, group, side, true, window, cx),
            None => {}
        }
    }
}

enum Destination {
    Editor(u64, Zone, AnyWindowHandle),
    Outside,
}

fn drop_hint(
    state: &RouteState,
    target: TabTarget,
    source: Surface,
    position: Point<Pixels>,
) -> Option<(u64, Zone, AnyWindowHandle)> {
    match drag_destination(state, target, source, position) {
        Some(Destination::Editor(group, zone, handle)) => Some((group, zone, handle)),
        _ => None,
    }
}

fn window_destination(
    state: &RouteState,
    target: TabTarget,
    window: AnyWindowHandle,
    position: Point<Pixels>,
) -> Option<Destination> {
    let mut content = None;
    for (&group, strip) in &state.surfaces {
        if strip.surface.window != window {
            continue;
        }
        let omit = (target.group() == group).then(|| target.file_id().unwrap_or(0));
        match strip.zone(position, omit) {
            Some(zone @ Zone::Strip(_, _)) => {
                return Some(Destination::Editor(group, zone, window));
            }
            Some(zone @ Zone::Content(_)) => {
                content = Some(Destination::Editor(group, zone, window))
            }
            None => {}
        }
    }
    content
}

#[cfg(not(windows))]
fn drag_destination(
    state: &RouteState,
    target: TabTarget,
    source: Surface,
    position: Point<Pixels>,
) -> Option<Destination> {
    window_destination(state, target, source.window, position)
}

#[cfg(windows)]
fn drag_destination(
    state: &RouteState,
    target: TabTarget,
    source: Surface,
    position: Point<Pixels>,
) -> Option<Destination> {
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        UI::WindowsAndMessaging::{GetWindowInfo, WINDOWINFO, WindowFromPoint},
    };

    fn client_rect(native: isize) -> Option<RECT> {
        let mut info = WINDOWINFO {
            cbSize: std::mem::size_of::<WINDOWINFO>() as u32,
            ..Default::default()
        };
        (unsafe { GetWindowInfo(native as HWND, &mut info) } != 0).then_some(info.rcClient)
    }

    let origin = client_rect(source.native)?;
    let screen = POINT {
        x: origin.left + (f32::from(position.x) * source.scale).round() as i32,
        y: origin.top + (f32::from(position.y) * source.scale).round() as i32,
    };
    let hovered = unsafe { WindowFromPoint(screen) } as isize;
    let Some(destination) = state
        .surfaces
        .values()
        .map(|strip| strip.surface)
        .find(|surface| surface.native == hovered)
    else {
        return Some(Destination::Outside);
    };
    let position = if hovered == source.native {
        position
    } else {
        let rect = client_rect(hovered)?;
        let x = (screen.x - rect.left) as f32 / destination.scale;
        let y = (screen.y - rect.top) as f32 / destination.scale;
        point(px(x), px(y))
    };
    window_destination(state, target, destination.window, position)
}
