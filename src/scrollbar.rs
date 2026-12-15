use gpui::{prelude::*, *};
use rustgit_client::diff::RowKind;
use std::{cell::Cell, ops::Range, rc::Rc};

const TRACK_WIDTH: Pixels = px(10.);
const MIN_THUMB: Pixels = px(18.);

#[derive(Clone, Default)]
pub(crate) struct Scrollbars(Rc<Cell<Option<Drag>>>);

#[derive(Clone, Default)]
pub(crate) struct ChangeStripes {
    marks: Rc<[(RowKind, Range<usize>)]>,
    rows: usize,
}

impl ChangeStripes {
    pub(crate) fn new(rows: usize, marks: impl Iterator<Item = (RowKind, Range<usize>)>) -> Self {
        Self {
            marks: marks.collect(),
            rows,
        }
    }

    fn paint(&self, track: Bounds<Pixels>, window: &mut Window) {
        let height = f32::from(track.size.height);
        if self.rows == 0 || height < 2. {
            return;
        }
        let scale = height / self.rows as f32;
        let paint = |start, end, color, window: &mut Window| {
            window.paint_quad(fill(
                Bounds::new(
                    point(track.right() - px(3.), track.top() + px(start)),
                    size(px(3.), px(end - start)),
                ),
                rgb(color),
            ));
        };
        // Merge marks that land on the same pixels to bound drawing work by track height.
        let mut bands: [Option<(f32, f32)>; 3] = [None; 3];
        let colors = [0x447152, 0x656e76, 0x43698d];
        for (kind, range) in self.marks.iter() {
            let index = match kind {
                RowKind::Added => 0,
                RowKind::Removed => 1,
                RowKind::Changed => 2,
                RowKind::Context => continue,
            };
            let start = (range.start as f32 * scale).floor().min(height - 2.);
            let end = (range.end as f32 * scale).ceil().clamp(start + 2., height);
            if let Some((previous, bottom)) = bands[index] {
                if start <= bottom {
                    bands[index] = Some((previous, bottom.max(end)));
                    continue;
                }
                paint(previous, bottom, colors[index], window);
            }
            bands[index] = Some((start, end));
        }
        for ((start, end), color) in bands
            .into_iter()
            .zip(colors)
            .filter_map(|(band, color)| band.map(|band| (band, color)))
        {
            paint(start, end, color, window);
        }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    axis: Axis,
    grab: Pixels,
    metrics: Metrics,
    fraction: f32,
}

#[derive(Clone)]
enum Source {
    Pixels(ScrollHandle, [bool; 2]),
    Markdown(ListState),
}

#[derive(Clone, Copy)]
struct Metrics {
    total: f32,
    visible: f32,
    start: f32,
}

struct Bar {
    axis: Axis,
    metrics: Metrics,
    track: Hitbox,
    thumb: Bounds<Pixels>,
}

impl Scrollbars {
    pub(crate) fn clear_drag(&self) {
        self.0.set(None);
    }

    pub(crate) fn pixels(
        &self,
        scroll: ScrollHandle,
        horizontal: bool,
        stripes: &ChangeStripes,
    ) -> impl IntoElement {
        let bars = self.clone();
        Self::overlay(
            Source::Pixels(scroll, [horizontal, true]),
            stripes.clone(),
            move |_, _| bars.clone(),
        )
    }

    pub(crate) fn markdown(&self, list: ListState) -> impl IntoElement {
        let bars = self.clone();
        Self::overlay(
            Source::Markdown(list),
            ChangeStripes::default(),
            move |_, _| bars.clone(),
        )
    }

    fn overlay(
        source: Source,
        stripes: ChangeStripes,
        scrollbars: impl Fn(&mut Window, &mut App) -> Self + 'static,
    ) -> impl IntoElement {
        let layout_source = source.clone();
        canvas(
            move |area, window, cx| {
                let drag = scrollbars(window, cx).0;
                let dragging = drag.get();
                let metrics = [Axis::Horizontal, Axis::Vertical].map(|axis| {
                    layout_source.metrics(axis, area).map(|metrics| {
                        dragging
                            .filter(|drag| drag.axis == axis)
                            .map_or(metrics, |drag| drag.metrics)
                    })
                });
                let bars = [
                    (Axis::Horizontal, metrics[0], metrics[1].is_some()),
                    (Axis::Vertical, metrics[1], metrics[0].is_some()),
                ]
                .map(|(axis, metrics, corner)| {
                    let metrics = metrics?;
                    let fraction = dragging
                        .filter(|drag| drag.axis == axis)
                        .map_or_else(|| metrics.fraction(), |drag| drag.fraction);
                    let thin = matches!(&layout_source, Source::Pixels(_, [true, false]));
                    Bar::layout(axis, area, corner, metrics, fraction, thin, window)
                });
                (bars, drag)
            },
            move |area, (bars, drag), window, _| {
                for bar in bars.iter().flatten() {
                    window.set_cursor_style(CursorStyle::Arrow, &bar.track);
                    let active = bar.track.is_hovered(window)
                        || drag.get().is_some_and(|drag| drag.axis == bar.axis);
                    let thin = matches!(&source, Source::Pixels(_, [true, false]));
                    let color = if active {
                        0x71737a
                    } else if thin {
                        0x393b40
                    } else {
                        0x55565b
                    };
                    window.paint_quad(fill(bar.thumb, rgb(color)).corner_radii(px(3.)));
                }
                let track = bars[1].as_ref().map_or_else(
                    || {
                        let mut bounds = area;
                        if bars[0].is_some() {
                            bounds.size.height -= TRACK_WIDTH;
                        }
                        bounds
                    },
                    |bar| bar.track.bounds,
                );
                stripes.paint(track, window);
                if bars.iter().any(Option::is_some) {
                    listen(bars, source, drag, window);
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

fn track(scroll: ScrollHandle, key: ElementId, axes: [bool; 2]) -> impl IntoElement {
    Scrollbars::overlay(
        Source::Pixels(scroll, axes),
        ChangeStripes::default(),
        move |window, cx| {
            window
                .use_keyed_state(key.clone(), cx, |_, _| Scrollbars::default())
                .read(cx)
                .clone()
        },
    )
}

pub(crate) fn list_bar(scroll: &UniformListScrollHandle) -> impl IntoElement {
    let key = ("list-scrollbar", Rc::as_ptr(&scroll.0) as usize);
    track(
        scroll.0.borrow().base_handle.clone(),
        key.into(),
        [false, true],
    )
}

pub(crate) fn list_view(list: UniformList, scroll: &UniformListScrollHandle) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(list.size_full().track_scroll(scroll.clone()))
        .child(list_bar(scroll))
}

pub(crate) trait ListScrollbar {
    fn with_scrollbar(self, scroll: &UniformListScrollHandle) -> Div;
}

impl ListScrollbar for UniformList {
    fn with_scrollbar(self, scroll: &UniformListScrollHandle) -> Div {
        list_view(self, scroll)
    }
}

pub(crate) fn viewport(
    content: Stateful<Div>,
    scroll: &ScrollHandle,
    key: &'static str,
    axis: Axis,
) -> Div {
    let axes = [axis == Axis::Horizontal, axis == Axis::Vertical];
    div()
        .relative()
        .min_w_0()
        .min_h_0()
        .child(content.track_scroll(scroll))
        .child(track(scroll.clone(), key.into(), axes))
}

impl Metrics {
    fn fraction(self) -> f32 {
        (self.start / (self.total - self.visible)).clamp(0., 1.)
    }
}

impl Source {
    fn metrics(&self, axis: Axis, area: Bounds<Pixels>) -> Option<Metrics> {
        match self {
            Self::Pixels(scroll, axes) => {
                if !axes[usize::from(axis == Axis::Vertical)] {
                    return None;
                }
                let overflow = f32::from(scroll.max_offset().along(axis));
                let visible = f32::from(area.size.along(axis));
                (overflow > 0.).then(|| Metrics {
                    total: visible + overflow,
                    visible,
                    start: f32::from(-scroll.offset().along(axis)),
                })
            }
            Self::Markdown(list) if axis == Axis::Vertical => markdown_metrics(list, area),
            Self::Markdown(_) => None,
        }
    }

    fn scroll_to(&self, drag: Drag) {
        match self {
            Self::Pixels(scroll, _) => {
                let mut offset = scroll.offset();
                let value = -(scroll.max_offset().along(drag.axis) * drag.fraction);
                match drag.axis {
                    Axis::Horizontal => offset.x = value,
                    Axis::Vertical => offset.y = value,
                }
                scroll.set_offset(offset);
            }
            Self::Markdown(list) => {
                let top = if drag.fraction == 1. {
                    drag.metrics.total
                } else {
                    drag.fraction * (drag.metrics.total - drag.metrics.visible)
                };
                let item_ix = top.floor() as usize;
                let offset_in_item = list
                    .bounds_for_item(item_ix)
                    .map_or(px(0.), |bounds| bounds.size.height * top.fract());
                list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item,
                });
            }
        }
    }
}

// Use block positions because the virtual list only measures nearby Markdown blocks.
fn markdown_metrics(list: &ListState, area: Bounds<Pixels>) -> Option<Metrics> {
    let count = list.item_count();
    let top = list.logical_scroll_top();
    let first = list.bounds_for_item(top.item_ix)?;
    let start = top.item_ix as f32 + item_fraction(top.offset_in_item, first.size.height);
    let mut last_visible = top.item_ix;
    let mut first_hidden = count;
    while first_hidden - last_visible > 1 {
        let middle = last_visible + (first_hidden - last_visible) / 2;
        if list
            .bounds_for_item(middle)
            .is_some_and(|bounds| bounds.top() < area.bottom())
        {
            last_visible = middle;
        } else {
            first_hidden = middle;
        }
    }
    let last = list.bounds_for_item(last_visible)?;
    let end = last_visible as f32 + item_fraction(area.bottom() - last.top(), last.size.height);
    let total = count as f32;
    let visible = end - start;
    (visible > 0. && total > visible).then_some(Metrics {
        total,
        visible,
        start,
    })
}

fn item_fraction(offset: Pixels, height: Pixels) -> f32 {
    if height > px(0.) {
        (f32::from(offset) / f32::from(height)).clamp(0., 1.)
    } else {
        0.
    }
}

impl Bar {
    fn layout(
        axis: Axis,
        area: Bounds<Pixels>,
        corner: bool,
        metrics: Metrics,
        fraction: f32,
        thin: bool,
        window: &mut Window,
    ) -> Option<Self> {
        let width = if thin { px(4.) } else { TRACK_WIDTH };
        let length = area.size.along(axis) - if corner { width } else { px(0.) };
        if length <= MIN_THUMB + px(1.) {
            return None;
        }
        let thumb_length =
            (length * (metrics.visible / metrics.total)).clamp(MIN_THUMB, length - px(1.));
        let thumb_start = (length - thumb_length) * fraction;
        let (track, thumb) = match axis {
            Axis::Horizontal => (
                Bounds::new(
                    point(area.left(), area.bottom() - width),
                    size(length, width),
                ),
                Bounds::new(
                    point(
                        area.left() + thumb_start,
                        area.bottom() - if thin { px(2.) } else { px(8.) },
                    ),
                    size(thumb_length, if thin { px(2.) } else { px(6.) }),
                ),
            ),
            Axis::Vertical => (
                Bounds::new(point(area.right() - width, area.top()), size(width, length)),
                Bounds::new(
                    point(area.right() - px(8.), area.top() + thumb_start),
                    size(px(6.), thumb_length),
                ),
            ),
        };
        Some(Self {
            axis,
            metrics,
            track: window.insert_hitbox(track, HitboxBehavior::BlockMouseExceptScroll),
            thumb,
        })
    }

    fn fraction_at(&self, cursor: Point<Pixels>, grab: Pixels) -> f32 {
        let position = cursor.along(self.axis) - self.track.bounds.origin.along(self.axis) - grab;
        let travel = self.track.bounds.size.along(self.axis) - self.thumb.size.along(self.axis);
        (f32::from(position) / f32::from(travel)).clamp(0., 1.)
    }
}

fn listen(
    bars: [Option<Bar>; 2],
    source: Source,
    drag: Rc<Cell<Option<Drag>>>,
    window: &mut Window,
) {
    let bars = Rc::new(bars);
    window.on_mouse_event({
        let bars = bars.clone();
        let source = source.clone();
        let drag = drag.clone();
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            let Some(bar) = bars
                .iter()
                .flatten()
                .find(|bar| bar.track.is_hovered(window))
            else {
                return;
            };
            let position = event.position.along(bar.axis) - bar.thumb.origin.along(bar.axis);
            let length = bar.thumb.size.along(bar.axis);
            let on_thumb = position >= px(0.) && position <= length;
            let grab = if on_thumb { position } else { length / 2. };
            let active = Drag {
                axis: bar.axis,
                grab,
                metrics: bar.metrics,
                fraction: bar.fraction_at(event.position, grab),
            };
            drag.set(Some(active));
            if !on_thumb {
                source.scroll_to(active);
            }
            window.refresh();
            cx.stop_propagation();
        }
    });
    window.on_mouse_event({
        let drag = drag.clone();
        move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let Some(mut active) = drag.get() else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                drag.set(None);
                window.refresh();
                return;
            }
            if let Some(bar) = bars.iter().flatten().find(|bar| bar.axis == active.axis) {
                active.fraction = bar.fraction_at(event.position, active.grab);
                source.scroll_to(active);
                drag.set(Some(active));
                window.refresh();
                cx.stop_propagation();
            }
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
        if phase == DispatchPhase::Capture
            && event.button == MouseButton::Left
            && drag.take().is_some()
        {
            window.refresh();
        }
    });
}
