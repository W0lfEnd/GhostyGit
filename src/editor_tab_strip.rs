use super::*;
use unicode_segmentation::UnicodeSegmentation;

const HEIGHT: Pixels = px(28.);
const GAP: Pixels = px(2.);
const MODIFIED: &str = "•";

#[derive(Clone, Copy)]
struct Insets {
    text_corner: f32,
    action_corner: f32,
    icon_gap: f32,
    action_gap: f32,
}

impl Insets {
    fn for_label(icon: bool, close: bool, squeeze: f32) -> Self {
        let action_gap = if close { 6. } else { 0. };
        let icon_gap = if icon { 6. } else { 0. };
        // Reduce the action spacing first, then reduce both corners and the file icon spacing.
        let action_shrink = 2. + action_gap;
        let first = (squeeze / action_shrink).clamp(0., 1.);
        let second = ((squeeze - action_shrink) / (6. + icon_gap * 0.5)).clamp(0., 1.);
        Self {
            text_corner: 8. - 4. * second,
            action_corner: 8. - 2. * first - 2. * second,
            icon_gap: icon_gap * (1. - 0.5 * second),
            action_gap: action_gap * (1. - first),
        }
    }

    fn width(self) -> f32 {
        self.text_corner + self.action_corner + self.icon_gap + self.action_gap
    }
}

pub(super) struct Label {
    pub title: SharedString,
    pub icon: Option<&'static str>,
    pub close: Option<Stateful<Div>>,
    pub close_left: bool,
    pub modified: bool,
    pub pinned: bool,
}

impl Label {
    fn insets(&self, squeeze: f32) -> Insets {
        Insets::for_label(self.icon.is_some(), self.close.is_some(), squeeze)
    }

    fn width(&self, measure: &impl Fn(&str) -> f32) -> f32 {
        let mut width = measure(&self.title) + 2.; // Borders.
        if self.icon.is_some() {
            width += 14.;
        }
        if self.modified {
            width += measure(MODIFIED) + 6.;
        }
        if self.pinned {
            width += 12. + 6.;
        }
        if self.close.is_some() {
            width += 16.;
        }
        width
    }

    fn mount(mut self, view: Stateful<Div>, insets: Insets) -> Stateful<Div> {
        let (left, right) = if self.close_left {
            (insets.action_corner, insets.text_corner)
        } else {
            (insets.text_corner, insets.action_corner)
        };
        view.pl(px(left))
            .pr(px(right))
            .when(self.close_left, |view| {
                view.children(self.close.take().map(|item| item.mr(px(insets.action_gap))))
            })
            .when_some(self.icon, |view, name| {
                let icon = if name.starts_with("file-") {
                    file_icon_image(name, px(14.))
                } else {
                    icon(name).size(px(14.))
                };
                view.child(icon.mr(px(insets.icon_gap)))
            })
            .child(tab_title(self.title))
            .when(self.modified, |view| {
                view.child(div().ml(px(6.)).text_color(rgb(TEXT)).child(MODIFIED))
            })
            .when(self.pinned, |view| {
                view.child(icon("pin-tab").size(px(12.)).ml(px(6.)))
            })
            .children(self.close.map(|item| item.ml(px(insets.action_gap))))
    }
}

pub(in crate::ui) fn tab_title(title: SharedString) -> impl IntoElement {
    TabTitle(title)
}

struct TabTitle(SharedString);

impl IntoElement for TabTitle {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for TabTitle {
    type RequestLayoutState = (TextStyle, Pixels, ShapedLine);
    type PrepaintState = ShapedLine;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let height = style.line_height.to_pixels(size.into(), window.rem_size());
        let line = window.text_system().shape_line(
            self.0.clone(),
            size,
            &[style.to_run(self.0.len())],
            None,
        );
        let width = line.width.ceil();
        let mut layout_style = Style::default();
        layout_style.min_size.width = px(0.).into();
        let layout = window.request_measured_layout(layout_style, move |known, _, _, _| {
            gpui::size(known.width.unwrap_or(width), known.height.unwrap_or(height))
        });
        (layout, (style, size, line))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (style, size, full): &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        if full.width <= bounds.size.width {
            return full.clone();
        }
        let dots = "...";
        let width = window
            .text_system()
            .layout_line(dots, *size, &[style.to_run(dots.len())], None)
            .width;
        let available = (bounds.size.width - width).max(px(0.));
        let end = self
            .0
            .grapheme_indices(true)
            .map(|(i, grapheme)| i + grapheme.len())
            .take_while(|&index| full.x_for_index(index) <= available)
            .last()
            .unwrap_or(0);
        let text: SharedString = format!("{}{dots}", &self.0[..end]).into();
        let run = style.to_run(text.len());
        window.text_system().shape_line(text, *size, &[run], None)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        line: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let _ = line.paint(bounds.origin, bounds.size.height, window, cx);
        });
    }
}

pub(super) struct Slot {
    pub view: Stateful<Div>,
    pub label: Option<Label>,
    pub width: Pixels,
}

impl Slot {
    fn preferred_width(&self, content_width: f32, squeeze: f32) -> f32 {
        let insets = self
            .label
            .as_ref()
            .map_or(0., |label| label.insets(squeeze).width());
        (content_width + insets).min(f32::from(self.width))
    }

    fn layout(self, squeeze: f32, width: Option<f32>) -> Stateful<Div> {
        let view = self.view.h(HEIGHT).max_w(self.width).flex_shrink_0();
        let Some(label) = self.label else {
            return view.w(width.map_or(self.width, px));
        };
        let mut insets = label.insets(squeeze);
        let view = view.when_some(width, |view, width| {
            let padding = insets.text_corner + insets.action_corner;
            let scale = ((width - 2.) / padding).clamp(0., 1.);
            insets.text_corner *= scale;
            insets.action_corner *= scale;
            view.w(px(width)).min_w_0().overflow_hidden()
        });
        label.mount(view, insets)
    }
}

pub(super) fn render(
    row: TabRow,
    slots: impl Iterator<Item = Slot>,
    id: ElementId,
    scroll: &ScrollHandle,
    scroll_key: &'static str,
) -> AnyElement {
    if row == TabRow::Pinned {
        return PinnedRow {
            id,
            slots: slots.collect(),
        }
        .into_any_element();
    }
    crate::scrollbar::viewport(
        div()
            .id(id)
            .min_w_0()
            .max_w_full()
            .flex()
            .items_center()
            .gap(GAP)
            .overflow_x_scroll()
            .children(slots.map(|slot| slot.layout(0., None))),
        scroll,
        scroll_key,
        Axis::Horizontal,
    )
    .max_w_full()
    .into_any_element()
}

struct PinnedRow {
    id: ElementId,
    slots: Vec<Slot>,
}

impl IntoElement for PinnedRow {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for PinnedRow {
    type RequestLayoutState = TextStyle;
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, TextStyle) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = HEIGHT.into();
        style.min_size.width = px(0.).into();
        (window.request_layout(style, [], cx), window.text_style())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        style: &mut TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let font_size = style.font_size.to_pixels(window.rem_size());
        let measure = |text: &str| {
            let line = window.text_system().layout_line(
                text,
                font_size,
                &[style.to_run(text.len())],
                None,
            );
            f32::from(line.width.ceil())
        };
        let mut widths: Vec<_> = self
            .slots
            .iter()
            .map(|slot| {
                slot.label
                    .as_ref()
                    .map_or(f32::from(slot.width), |label| label.width(&measure))
            })
            .collect();
        let count = widths.len();
        let gaps = count.saturating_sub(1) as f32;
        let gap = f32::from(GAP).min(f32::from(bounds.size.width) / (gaps + 1.));
        let budget = (f32::from(bounds.size.width) - gap * gaps).max(0.);
        let preferred: f32 = self
            .slots
            .iter()
            .zip(&widths)
            .map(|(slot, &width)| slot.preferred_width(width, 0.))
            .sum();
        let squeeze = (preferred - budget).max(0.) / count.max(1) as f32;
        for (slot, width) in self.slots.iter().zip(&mut widths) {
            *width = slot.preferred_width(*width, squeeze);
        }
        limit_longest(&mut widths, budget);

        let mut x = bounds.left();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.slots
                .drain(..)
                .zip(widths)
                .filter(|(_, width)| *width >= 2.)
                .map(|(slot, width)| {
                    let mut tab = slot.layout(squeeze, Some(width)).into_any_element();
                    tab.layout_as_root(
                        size(
                            AvailableSpace::Definite(px(width)),
                            AvailableSpace::Definite(HEIGHT),
                        ),
                        window,
                        cx,
                    );
                    tab.prepaint_at(point(x, bounds.top()), window, cx);
                    x += px(width + gap);
                    tab
                })
                .collect()
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut TextStyle,
        children: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for child in children {
                child.paint(window, cx);
            }
        });
    }
}

fn limit_longest(widths: &mut [f32], mut budget: f32) {
    if widths.iter().sum::<f32>() <= budget {
        return;
    }
    let mut sorted = widths.to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    for (index, width) in sorted.iter().enumerate() {
        let limit = budget / (sorted.len() - index) as f32;
        if *width >= limit {
            for width in widths {
                *width = width.min(limit);
            }
            return;
        }
        budget -= width;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn compression_keeps_short_tabs_until_longer_tabs_reach_their_width() {
        let mut widths = [240., 86., 160., 121.];
        limit_longest(&mut widths, 470.);
        assert_eq!(widths, [131.5, 86., 131.5, 121.]);
        limit_longest(&mut widths, 128.);
        assert_eq!(widths, [32.; 4]);
        limit_longest(&mut widths, 200.);
        assert_eq!(widths, [32.; 4]);
    }

    #[test]
    fn compression_preserves_the_file_icon_gap_until_action_insets_shrink() {
        let first = Insets::for_label(true, true, 8.);
        assert_eq!(
            (first.action_gap, first.action_corner, first.icon_gap),
            (0., 6., 6.)
        );
        let last = Insets::for_label(true, true, 30.);
        assert_eq!(
            (last.text_corner, last.action_corner, last.icon_gap),
            (4., 4., 3.)
        );
    }
}
