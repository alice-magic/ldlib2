//! `ScrollerView`, `VirtualScrollerView` and `VirtualHeightIndex` — a window on something larger.
//!
//! # What "virtual" means here
//!
//! Java has a second view for long lists, which makes an element only for the rows near the window, and
//! finds out how high they are once they have been drawn. There is no game to wait for here, but a row
//! still costs what it cost there: it is matched against every stylesheet, laid out, and walked over for
//! drawing, hits and ticks. And its height is still not known before the solver had it. So both the few
//! elements and [`VirtualHeightIndex`] earn their place. What goes is the tick between a layout and the
//! measuring: a row tells of its layout, and the frame it appears in already has it right.
//!
//! The rest of `VirtualScrollerView` is its base class with one method overridden, and so it is the same
//! struct here. [`ScrollerView::set_rows`] makes any view one of rows; the name of the element, and that
//! the inspector shows its properties, is all that `virtual-scroller-view` adds.
//!
//! What is in a view goes into [`ScrollerView::container`], with the methods every element has.
//! `addScrollViewChild` and its five siblings were those.
//!
//! # Deviations
//!
//! - Rows that are still near the window stay as they are when it moves. Java makes all of them again
//!   for every step, and what was hovered or focused in one is gone.
//! - Rows are given by their number and not as a list of items. Whoever has the items closes over them.
//! - What is in the window stays there while rows above it turn out higher or lower than estimated, and
//!   a view that is at its end stays at its end.
//! - Turning `adaptive-width` or `adaptive-height` off gives the view its own size back.
//! - The positions the view works out are above what is set from code, so that they are not saved.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::mem::swap;
use std::rc::Rc;

use glam::Vec2;
use taffy::{Display, FlexDirection, Position};

use super::super::style::engine::StyleOrigin;
use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::Length;
use super::super::widget::{EventKind, StyleGroup, UIElement, UIEvent, Widget};
use super::keywords::{Axis, ScrollDisplay, ScrollerMode, VirtualItemHeightMode};
use super::range::RangeBar;
use super::skin::{self, texture};
use super::{Bindable, Own, ReadStyle, Toolkit, method, watch};
use crate::syncdata::Subscription;

// ---- scroll bars ----

/// `horizontalClamp` and `verticalClamp` — a step of the wheel, as a part of `hidden` pixels, that goes
/// `least` pixels and `most` of them. With nothing hidden there is no step.
pub(super) fn limit_step(step: f32, (least, most): (f32, f32), hidden: f32) -> f32 {
    if hidden <= 0.0 {
        return 0.0;
    }
    step.abs().max(least / hidden).min(most / hidden) * step.signum()
}

/// Makes a scroll bar as large as the part that is `seen`, and shows it when it should be there. True
/// when it is.
pub(super) fn fit_scroller(
    scroller: &UIElement,
    seen: f32,
    display: ScrollDisplay,
    does_scroll: bool,
) -> bool {
    if let Some(bar) = scroller.widget::<RangeBar>() {
        bar.set_bar_size(seen * 100.0);
    }
    let is_shown = does_scroll
        && match display {
            ScrollDisplay::Auto => seen < 1.0,
            ScrollDisplay::Always => true,
            ScrollDisplay::Never => false,
        };
    let layout = scroller.layout().at(StyleOrigin::Important);
    layout.display(if is_shown {
        Display::Flex
    } else {
        Display::None
    });
    is_shown
}

/// How much of `whole` is seen through `window`, from 0 to 1.
pub(super) fn part_seen(window: f32, whole: f32) -> f32 {
    if whole > 0.0 {
        (window / whole).min(1.0)
    } else {
        1.0
    }
}

// ---- the view ----

type RowMaker = Rc<dyn Fn(usize) -> UIElement>;

/// `ScrollerView` and `VirtualScrollerView`.
pub struct ScrollerView {
    kit: Toolkit,
    own: Own,
    is_virtual: bool,
    /// `verticalContainer` — the window, and the scroller next to it.
    pub upper: UIElement,
    /// `viewPort` — the window.
    pub port: UIElement,
    /// `viewContainer` — what is moved behind it. Everything to be scrolled goes in here.
    pub container: UIElement,
    /// `horizontalScroller`, a [`RangeBar`].
    pub horizontal: UIElement,
    /// `verticalScroller`, a [`RangeBar`].
    pub vertical: UIElement,
    heights: RefCell<VirtualHeightIndex>,
    /// `itemUIProvider`.
    make_row: RefCell<Option<RowMaker>>,
    /// `mountedRows`.
    mounted: RefCell<BTreeMap<usize, UIElement>>,
    /// Goes up when the view is filled anew.
    filling: Cell<usize>,
}

impl ScrollerView {
    /// `new ScrollerView()`.
    pub fn new(kit: &Toolkit) -> Self {
        let upper = kit.part("__scroller_view_vertical-container__");
        upper.layout().flex(Some(1.0));
        upper.layout().flex_direction(FlexDirection::Row);
        let port = kit.part("__scroller_view_view-port__");
        port.layout().flex(Some(1.0)).padding_all(5.0);
        port.style().set_overflow_visible(false);
        port.style().set_background(texture(skin::BORDER));
        let container = kit.part("__scroller_view_view-container__");
        let scroller = |axis, class: &str| {
            let scroller = kit.element(RangeBar::scroller(kit, axis));
            scroller.add_class(class);
            scroller
        };
        let horizontal = scroller(Axis::Horizontal, "__scroller_view_horizontal-scroller__");
        let vertical = scroller(Axis::Vertical, "__scroller_view_vertical-scroller__");

        let inner = kit.element(super::Plain);
        inner.layout().flex(Some(1.0));
        inner.add_child(&container);
        port.add_child(&inner);
        upper.add_child(&port);
        upper.add_child(&vertical);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            is_virtual: false,
            upper,
            port,
            container,
            horizontal,
            vertical,
            heights: RefCell::default(),
            make_row: RefCell::default(),
            mounted: RefCell::default(),
            filling: Cell::new(0),
        }
    }

    /// `new VirtualScrollerView()`.
    pub fn virtual_rows(kit: &Toolkit) -> Self {
        Self {
            is_virtual: true,
            ..Self::new(kit)
        }
    }

    fn scroller(&self, axis: Axis) -> &UIElement {
        match axis {
            Axis::Horizontal => &self.horizontal,
            Axis::Vertical => &self.vertical,
        }
    }

    /// How far a scroller is, from 0 to 1.
    fn scrolled(&self, axis: Axis) -> f32 {
        let bar = self.scroller(axis).widget::<RangeBar>();
        bar.map_or(0.0, RangeBar::normalized)
    }

    /// `getContainerWidth` and `getContainerHeight` — how much there is to see. What is in the container
    /// may stick out of it, which its own size does not say.
    pub fn content_extent(&self) -> Vec2 {
        let children = self.container.children().into_iter();
        let ends = children
            .filter(UIElement::is_displayed)
            .map(|child| child.location() + child.size());
        let mut extent = ends.fold(self.container.size(), Vec2::max);
        if self.row_count() > 0 {
            extent.y = self.rows_height();
        }
        extent
    }

    /// How many pixels are out of the window.
    fn hidden(&self) -> Vec2 {
        (self.content_extent() - self.port.content_size()).max(Vec2::ZERO)
    }

    /// How far the window is from the top left of what is in it.
    pub fn offset(&self) -> Vec2 {
        let scrolled = Axis::BOTH.map(|axis| self.scrolled(axis));
        self.hidden() * Vec2::from_array(scrolled)
    }

    /// Moves the window there, or as near as it gets.
    pub fn scroll_to_offset(&self, offset: Vec2) {
        let hidden = self.hidden();
        for axis in Axis::BOTH {
            let (hidden, bar) = (axis.of(hidden), self.scroller(axis).widget::<RangeBar>());
            if let Some(bar) = bar.filter(|_| hidden > 0.0) {
                bar.set_normalized(axis.of(offset) / hidden, true);
            }
        }
    }

    /// `scrollToChild` — moves the window as little as it takes to have all of `child` in it, which may
    /// be anywhere in the container. One larger than the window has its start shown.
    ///
    /// False when it is not in there, or has not been laid out yet.
    pub fn scroll_to(&self, child: &UIElement) -> bool {
        let (window, size) = (self.port.content_size(), child.size());
        let is_laid_out = window.cmpgt(Vec2::ZERO).all() && size.cmpgt(Vec2::ZERO).any();
        let is_inside = *child != self.container && self.container.is_ancestor_of(child);
        if !is_laid_out || !is_inside {
            return false;
        }
        let start = child.position() - self.container.position();
        let mut target = self.offset();
        for (target, start, size, window) in [
            (&mut target.x, start.x, size.x, window.x),
            (&mut target.y, start.y, size.y, window.y),
        ] {
            if start < *target || size > window {
                *target = start;
            } else if start + size > *target + window {
                *target = start + size - window;
            }
        }
        self.scroll_to_offset(target);
        true
    }

    /// `scrollToChildDelayed` — the same, or else once `child` has been laid out.
    pub fn scroll_to_when_laid_out(&self, child: &UIElement) {
        let Some(own) = self.own.get().filter(|_| !self.scroll_to(child)) else {
            return;
        };
        let waiting: Rc<RefCell<Option<Subscription>>> = Rc::default();
        let once = Rc::clone(&waiting);
        let listener = child.on(
            EventKind::LayoutChanged,
            method(&own, move |own: &Self, event| {
                if let Some(mut waiting) = once.take() {
                    waiting.unsubscribe();
                    own.scroll_to(&event.current);
                }
            }),
        );
        waiting.replace(Some(listener));
    }

    /// `onScrollWheel`. In a view that scrolls both ways, shift is for the other one, for almost no mouse
    /// has a wheel for that.
    fn on_wheel(&self, event: &mut UIEvent) {
        let Some(own) = self.own.get() else {
            return;
        };
        let mut delta = event.delta;
        let mode: ScrollerMode = own.keyword(P::SCROLLER_VIEW_MODE);
        match mode {
            ScrollerMode::Both if event.modifiers.shift => swap(&mut delta.x, &mut delta.y),
            ScrollerMode::Horizontal if delta.x == 0.0 => delta.x = delta.y,
            _ => {}
        }
        for axis in Axis::BOTH {
            let bar = self.scroller(axis).widget::<RangeBar>();
            if let Some(bar) = bar.filter(|_| mode.scrolls(axis)) {
                bar.scroll_by_wheel(axis.of(delta));
            }
        }
    }

    /// `updateScrollers`.
    fn refresh(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        // In something hidden everything is 0 large, and an adaptive size worked out from that would
        // stay. Along one axis alone 0 is a size: that of a tab strip without tabs.
        if !own.is_displayed() || own.size() == Vec2::ZERO {
            return;
        }
        let (window, whole) = (self.port.content_size(), self.content_extent());
        let mode: ScrollerMode = own.keyword(P::SCROLLER_VIEW_MODE);
        let fit = |axis: Axis, display| {
            let seen = part_seen(axis.of(window), axis.of(whole));
            let display = own.keyword(display);
            fit_scroller(self.scroller(axis), seen, display, mode.scrolls(axis))
        };
        fit(Axis::Horizontal, P::SCROLLER_HORIZONTAL_DISPLAY);
        let has_corner = fit(Axis::Vertical, P::SCROLLER_VERTICAL_DISPLAY);
        let important = |element: &UIElement| element.layout().at(StyleOrigin::Important);
        important(&self.horizontal).margin_right(if has_corner {
            own.float(P::SCROLLER_VIEW_MARGIN)
        } else {
            0.0
        });

        let (layout, around) = (important(&own), own.size() - window);
        if own.flag(P::ADAPTIVE_WIDTH) {
            layout.width(whole.x + around.x);
        } else {
            layout.unset(P::WIDTH);
        }
        if own.flag(P::ADAPTIVE_HEIGHT) {
            layout.height(whole.y + around.y);
        } else {
            layout.unset(P::HEIGHT);
        }
        self.place();
    }

    /// `onHorizontalScroll` and `onVerticalScroll` — moves what is in the window to where the scrollers
    /// are.
    fn place(&self) {
        let offset = self.offset();
        let layout = self.container.layout().at(StyleOrigin::Important);
        layout.left(-offset.x).top(-offset.y);
        self.mount_rows();
    }

    // ---- rows ----

    /// `setItems` and `setItemUIProvider` — fills the view with that many rows, below each other, and
    /// has `make` make each when it comes near the window. What a row was before is forgotten. A row is
    /// part of the view: its styles are defaults, and it is not saved.
    pub fn set_rows(&self, count: usize, make: impl Fn(usize) -> UIElement + 'static) -> &Self {
        self.make_row.replace(Some(Rc::new(make)));
        self.reset_rows(count);
        self
    }

    /// `getItemCount`.
    pub fn row_count(&self) -> usize {
        self.heights.borrow().len()
    }

    /// `getTotalVirtualHeight` — of all rows, as far as is known.
    pub fn rows_height(&self) -> f32 {
        self.heights.borrow().total_height()
    }

    /// `mountedRows` — which rows have an element now, and the one `make` made for each.
    pub fn mounted_rows(&self) -> Vec<(usize, UIElement)> {
        let mounted = self.mounted.borrow();
        let row =
            |(index, row): (&usize, &UIElement)| Some((*index, row.children().first()?.clone()));
        mounted.iter().filter_map(row).collect()
    }

    /// `resetHeightIndex` and `refreshVisibleItems`.
    fn reset_rows(&self, count: usize) {
        let Some(own) = self.own.get() else {
            return;
        };
        self.heights.replace(VirtualHeightIndex::new(
            own.keyword(P::VIRTUAL_ITEM_HEIGHT_MODE),
            count,
            own.float(P::VIRTUAL_ESTIMATED_ITEM_HEIGHT),
        ));
        self.filling.set(self.filling.get() + 1);
        for row in self.mounted.take().into_values() {
            row.remove_self();
        }
        self.place();
    }

    fn mount_rows(&self) {
        let layout = self.container.layout().at(StyleOrigin::Important);
        let count = self.row_count();
        if count == 0 {
            layout.unset(P::HEIGHT);
            return;
        }
        layout.height(self.rows_height());
        let (window, top) = (self.port.content_size().y, self.offset().y);
        let make = self.make_row.borrow().clone();
        let (Some(own), Some(make)) = (self.own.get().filter(|_| window > 0.0), make) else {
            return;
        };
        let spare = own.float(P::VIRTUAL_OVERSCAN_PIXELS).max(0.0);
        let near = {
            let heights = self.heights.borrow();
            heights.index_at(top - spare)..=heights.index_at(top + window + spare)
        };
        // Nothing is borrowed while a row comes or goes, for that may move the window, or fill the view
        // with other rows. Then these are not wanted any more.
        let filling = self.filling.get();
        let mut gone = self.mounted.take();
        let kept = gone.extract_if(.., |index, _| near.contains(index));
        let kept = kept.collect();
        self.mounted.replace(kept);
        for row in gone.into_values() {
            row.remove_self();
        }
        for index in near {
            if self.filling.get() != filling {
                return;
            }
            let mounted = self.mounted.borrow().get(&index).cloned();
            let row = mounted.unwrap_or_else(|| {
                let row = self.mount_row(&own, index, &make);
                let replaced = if self.filling.get() == filling {
                    self.mounted.borrow_mut().insert(index, row.clone())
                } else {
                    Some(row.clone())
                };
                if let Some(replaced) = replaced {
                    replaced.remove_self();
                }
                row
            });
            let start = self.heights.borrow().offset(index);
            row.layout().at(StyleOrigin::Important).top(start);
        }
    }

    /// `createMountedRow`.
    fn mount_row(&self, own: &UIElement, index: usize, make: &RowMaker) -> UIElement {
        let row = self.kit.element(super::Plain);
        row.layout().position_type(Position::Absolute);
        row.layout().width(Length::Percent(100.0));
        row.add_child(&make(index));
        row.mark_as_internal();
        row.on(
            EventKind::LayoutChanged,
            method(own, move |own: &Self, event| {
                own.measure_row(index, event.current.size().y);
            }),
        );
        self.container.add_child(&row);
        row
    }

    /// `updateMeasuredItemHeight`.
    fn measure_row(&self, index: usize, height: f32) {
        let (mut top, before) = (self.offset().y, self.rows_height());
        let is_above = self.heights.borrow().offset(index) < top;
        let is_at_end = self.scrolled(Axis::Vertical) >= 1.0;
        if height <= 0.0 || !self.heights.borrow_mut().measure(index, height) {
            return;
        }
        if is_above {
            top += self.rows_height() - before;
        }
        let hidden = self.hidden().y;
        if is_at_end {
            top = hidden;
        }
        let bar = self.vertical.widget::<RangeBar>();
        if let Some(bar) = bar.filter(|_| hidden > 0.0) {
            bar.set_normalized(top / hidden, false);
        }
        self.place();
    }
}

impl Widget for ScrollerView {
    fn element_name(&self) -> &str {
        if self.is_virtual {
            "virtual-scroller-view"
        } else {
            "scroller-view"
        }
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_child(&self.upper);
        element.add_child(&self.horizontal);
        element.on(EventKind::MouseWheel, UIEvent::stop_propagation);
        self.port
            .on(EventKind::MouseWheel, method(element, Self::on_wheel));
        for part in [&self.port, &self.container] {
            part.on(
                EventKind::LayoutChanged,
                method(element, |own: &Self, _| own.refresh()),
            );
        }
        const VIEW: &[super::PropertyId] = &[
            P::SCROLLER_VIEW_MARGIN,
            P::SCROLLER_VIEW_MODE,
            P::SCROLLER_VERTICAL_DISPLAY,
            P::SCROLLER_HORIZONTAL_DISPLAY,
            P::ADAPTIVE_WIDTH,
            P::ADAPTIVE_HEIGHT,
        ];
        watch(element, VIEW, Self::refresh);
        watch(element, Self::ROWS.1, |own: &Self| {
            own.reset_rows(own.row_count());
        });
        for axis in Axis::BOTH {
            let Some(bar) = self.scroller(axis).widget::<RangeBar>() else {
                continue;
            };
            let place = element.downgrade();
            bar.on_change(move |_| {
                let own = place.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.place();
                }
            });
            let limited = element.downgrade();
            bar.set_step_limit(move |step| {
                let Some(element) = limited.upgrade() else {
                    return step;
                };
                let hidden = element.widget::<Self>().map(Self::hidden);
                let pixels = (
                    element.float(P::MIN_SCROLL_PIXEL),
                    element.float(P::MAX_SCROLL_PIXEL),
                );
                limit_step(step, pixels, axis.of(hidden.unwrap_or_default()))
            });
        }
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const BOTH: &[StyleGroup] = &[ScrollerView::VIEW, ScrollerView::ROWS];
        if self.is_virtual { BOTH } else { &BOTH[..1] }
    }

    fn content_host(&self, _: &UIElement) -> UIElement {
        self.container.clone()
    }
}

impl ScrollerView {
    const VIEW: StyleGroup = (
        "ScrollerViewStyle",
        &[
            P::SCROLLER_VIEW_MARGIN,
            P::SCROLLER_VIEW_MODE,
            P::SCROLLER_VERTICAL_DISPLAY,
            P::SCROLLER_HORIZONTAL_DISPLAY,
            P::ADAPTIVE_WIDTH,
            P::ADAPTIVE_HEIGHT,
            P::MIN_SCROLL_PIXEL,
            P::MAX_SCROLL_PIXEL,
        ],
    );
    const ROWS: StyleGroup = (
        "VirtualScrollerViewStyle",
        &[
            P::VIRTUAL_ITEM_HEIGHT_MODE,
            P::VIRTUAL_ESTIMATED_ITEM_HEIGHT,
            P::VIRTUAL_OVERSCAN_PIXELS,
        ],
    );
}

// ---- heights ----

/// Heights this near each other are the same.
const HEIGHT_TOLERANCE: f32 = 0.001;

/// `VirtualHeightIndex` — how high each row is and where it starts, where most are only estimated.
/// Looking up either way and changing one takes a time that grows with the logarithm of how many there
/// are.
pub struct VirtualHeightIndex {
    mode: VirtualItemHeightMode,
    estimate: f32,
    /// How much higher than estimated each row is.
    extra: Vec<f32>,
    /// `deltas` — sums of those, as a Fenwick tree, which starts at 1.
    sums: Vec<f32>,
}

impl Default for VirtualHeightIndex {
    fn default() -> Self {
        Self::new(VirtualItemHeightMode::Variable, 0, 1.0)
    }
}

impl VirtualHeightIndex {
    /// `setMode` and `reset` — `count` rows of which nothing is known.
    pub fn new(mode: VirtualItemHeightMode, count: usize, estimate: f32) -> Self {
        Self {
            mode,
            estimate: estimate.max(HEIGHT_TOLERANCE),
            extra: vec![0.0; count],
            sums: vec![0.0; count + 1],
        }
    }

    /// `getItemCount`.
    pub fn len(&self) -> usize {
        self.extra.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.extra.is_empty()
    }

    /// `getTotalHeight`.
    pub fn total_height(&self) -> f32 {
        self.offset(self.len())
    }

    /// `getOffset` — where a row starts. Past the last one, where that ends.
    pub fn offset(&self, index: usize) -> f32 {
        let index = index.min(self.len());
        let mut sum = index as f32 * self.estimate;
        let mut at = index;
        while at > 0 {
            sum += self.sums[at];
            at &= at - 1;
        }
        sum
    }

    /// `findIndexAtOffset` — the row that far down. The first above it, the last below, and 0 when there
    /// are none.
    pub fn index_at(&self, offset: f32) -> usize {
        // How many start at or before it. The first does in any case.
        let (mut low, mut high) = (1, self.len());
        while low < high {
            let middle = low + (high - low) / 2;
            if self.offset(middle) <= offset {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low - 1
    }

    /// `updateMeasuredHeight` — says how high a row turned out. False when that is no news, there is no
    /// such row, or none is measured.
    pub fn measure(&mut self, index: usize, height: f32) -> bool {
        let Some(extra) = self.extra.get_mut(index) else {
            return false;
        };
        let next = height.max(0.0) - self.estimate;
        let change = next - *extra;
        if self.mode == VirtualItemHeightMode::Fixed || change.abs() <= HEIGHT_TOLERANCE {
            return false;
        }
        *extra = next;
        let mut at = index + 1;
        while at < self.sums.len() {
            self.sums[at] += change;
            at += at.isolate_lowest_one();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::widget::ModularUI;
    use super::super::fixture::{Bench, NONE, SHIFT, drag, of, wheel};
    use super::*;
    use crate::gui::ui::widget::fixture::restyle;
    use crate::utils::Rng;

    /// A view of 60 by 50, so with a window of 50 by 40, on a box of that size.
    fn view(
        bench: &Bench,
        style: &str,
        width: f32,
        height: f32,
    ) -> (UIElement, UIElement, ModularUI) {
        let view = bench.load(&format!(
            r#"<scroller-view style="width: 60; height: 50; {style}">
                 <element id="content" style="width: {width}; height: {height}"/>
               </scroller-view>"#
        ));
        let content = view.find("content").unwrap();
        assert_eq!(
            content.parent().as_ref(),
            Some(&of::<ScrollerView>(&view).container)
        );
        let ui = bench.show(&view);
        assert!(ui.settle());
        (view, content, ui)
    }

    #[test]
    fn a_view_scrolls_no_further_than_its_content() {
        let bench = Bench::new();
        let (element, content, ui) = view(&bench, "scroller-view-mode: vertical", 10.0, 240.0);
        let view = of::<ScrollerView>(&element);
        assert!(view.vertical.is_displayed() && !view.horizontal.is_displayed());
        assert_eq!(content.position(), Vec2::splat(5.0));
        // A tenth of 200 would be 20, but a step is 7 at most.
        wheel(&ui, 20.0, 20.0, (0.0, -1.0));
        assert_eq!(content.position(), Vec2::new(5.0, -2.0));
        for _ in 0..50 {
            wheel(&ui, 20.0, 20.0, (0.0, -1.0));
        }
        assert_eq!(
            (view.offset(), content.position().y),
            (Vec2::new(0.0, 200.0), -195.0)
        );
        view.scroll_to_offset(Vec2::new(50.0, 9000.0));
        ui.settle();
        assert_eq!(content.position(), Vec2::new(5.0, -195.0));

        // With less in it, the end is somewhere else.
        restyle(&content, "height: 60");
        assert!(ui.settle());
        assert_eq!((view.offset().y, content.position().y), (20.0, -15.0));
        restyle(&content, "height: 30");
        assert!(ui.settle());
        assert_eq!((view.offset().y, content.position().y), (0.0, 5.0));
        assert!(!view.vertical.is_displayed());
        wheel(&ui, 20.0, 20.0, (0.0, 1.0));
        assert_eq!(content.position().y, 5.0);
    }

    #[test]
    fn shift_turns_the_wheel_the_other_way() {
        let bench = Bench::new();
        let (element, content, ui) = view(&bench, "", 500.0, 500.0);
        let moved = |delta: (f32, f32), modifiers| {
            of::<ScrollerView>(&element).scroll_to_offset(Vec2::splat(100.0));
            ui.settle();
            let before = content.position();
            ui.set_modifiers(modifiers);
            wheel(&ui, 20.0, 20.0, delta);
            let moved = before - content.position();
            moved.round()
        };
        assert_eq!(moved((0.0, -1.0), NONE), Vec2::new(0.0, 7.0));
        assert_eq!(moved((0.0, -1.0), SHIFT), Vec2::new(7.0, 0.0));
        assert_eq!(moved((1.0, 0.0), NONE), Vec2::new(-7.0, 0.0));
        restyle(&element, "scroller-view-mode: horizontal");
        ui.settle();
        assert_eq!(moved((0.0, -1.0), NONE), Vec2::new(7.0, 0.0));
        restyle(&element, "scroller-view-mode: vertical");
        ui.settle();
        assert_eq!(
            moved((0.0, -1.0), SHIFT),
            Vec2::new(0.0, 7.0),
            "nothing to swap with"
        );
    }

    #[test]
    fn scroll_bars_are_there_when_they_are_wanted() {
        let bench = Bench::new();
        let (element, content, ui) = view(&bench, "", 20.0, 20.0);
        let view = of::<ScrollerView>(&element);
        let shown = |style: &str| {
            restyle(&element, style);
            assert!(ui.settle());
            (view.horizontal.is_displayed(), view.vertical.is_displayed())
        };
        assert_eq!(shown(""), (false, false));
        assert_eq!(shown("scroller-vertical-display: always"), (false, true));
        assert_eq!(view.port.size(), Vec2::new(55.0, 50.0));
        restyle(&content, "width: 90");
        assert_eq!(shown(""), (true, true));
        assert_eq!(view.horizontal.size().x, 55.0, "clear of the corner");
        assert_eq!(shown("scroller-horizontal-display: never"), (false, true));

        let bar = of::<RangeBar>(&view.vertical);
        restyle(&content, "height: 100");
        ui.settle();
        assert_eq!(bar.handle.size().y, bar.container.size().y * 0.4);
        let at = bar.handle.position() + Vec2::ONE;
        drag(&ui, at.into(), (at.x, 300.0));
        assert_eq!(view.offset().y, 60.0);
    }

    #[test]
    fn a_view_can_be_as_large_as_its_content() {
        let bench = Bench::new();
        let (element, content, ui) = view(&bench, "adaptive-height: true", 20.0, 73.0);
        assert_eq!(element.size(), Vec2::new(60.0, 83.0));
        restyle(&content, "height: 20");
        assert!(ui.settle());
        assert_eq!(element.size().y, 30.0);
        restyle(&element, "adaptive-height: false");
        assert!(ui.settle());
        assert_eq!(element.size().y, 50.0);
    }

    #[test]
    fn an_element_is_brought_into_view() {
        let bench = Bench::new();
        let (element, content, ui) = view(&bench, "scroller-view-mode: vertical", 10.0, 300.0);
        let view = of::<ScrollerView>(&element);
        let mark = bench.kit.child(
            &content,
            "mark",
            "position: absolute; top: 100; height: 10; width: 5",
        );
        assert!(!view.scroll_to(&mark), "not laid out yet");
        view.scroll_to_when_laid_out(&mark);
        assert!(ui.settle());
        assert_eq!(view.offset().y, 70.0, "at the bottom");
        let to = |top: i32, height: i32| {
            restyle(&mark, &format!("top: {top}; height: {height}"));
            ui.settle();
            assert!(view.scroll_to(&mark));
            ui.settle();
            view.offset().y
        };
        assert_eq!(to(80, 10), 70.0, "it is there already");
        assert_eq!(to(30, 10), 30.0, "at the top");
        assert_eq!(to(200, 90), 200.0, "too high, from its start");
        assert_eq!(to(290, 10), 260.0);
        let elsewhere = bench.kit.element("", "width: 5; height: 5");
        assert!(!view.scroll_to(&elsewhere) && !view.scroll_to(&view.container));
    }

    #[test]
    fn only_rows_near_the_window_are_elements() {
        let bench = Bench::new();
        let element = bench.load(
            r#"<virtual-scroller-view style="width: 60; height: 50; virtual-overscan-pixels: 10"/>"#,
        );
        let view = of::<ScrollerView>(&element);
        let made = Rc::new(Cell::new(0));
        let (counted, kit) = (Rc::clone(&made), bench.tools.clone());
        // Every third is 20 high, and the others 10 as estimated.
        view.set_rows(3000, move |index| {
            counted.set(counted.get() + 1);
            let row = kit.element(crate::gui::ui::widget::Plain);
            row.set_id(&format!("row{index}"));
            row.layout()
                .height(if index % 3 == 2 { 20.0 } else { 10.0 });
            row
        });
        assert_eq!(made.get(), 0, "there is no window yet");
        let ui = bench.show(&element);
        assert!(ui.settle());
        let rows = || {
            view.mounted_rows()
                .iter()
                .map(|(index, _)| *index)
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(), [0, 1, 2, 3, 4], "50 pixels");
        assert_eq!(view.rows_height(), 30_010.0);
        let tops = |index: usize| element.find(&format!("row{index}")).unwrap().position().y;
        assert_eq!((tops(0), tops(2), tops(3)), (5.0, 25.0, 45.0));

        let kept = element.find("row4").unwrap();
        view.scroll_to_offset(Vec2::new(0.0, 25.0));
        assert!(ui.settle());
        assert_eq!(element.find("row4"), Some(kept), "the same element");
        assert!((tops(4) - (5.0 + 50.0 - 25.0)).abs() < 0.1);

        view.scroll_to_offset(Vec2::new(0.0, 1e9));
        assert!(ui.settle());
        assert_eq!(rows().last(), Some(&2999));
        assert!(rows().len() < 12, "{:?}", rows());
        let last = element.find("row2999").unwrap();
        let bottom = last.position().y + last.size().y;
        assert!((bottom - 45.0).abs() < 0.1, "{bottom}");
        assert!(made.get() < 60, "{}", made.get());

        view.set_rows(0, |_| unreachable!());
        assert!(ui.settle());
        assert_eq!((rows().len(), view.container.children().len()), (0, 0));
        assert_eq!(view.offset(), Vec2::ZERO);
    }

    #[test]
    fn a_row_may_move_the_window_or_fill_the_view_while_it_is_made() {
        let bench = Bench::new();
        let element = bench.load(r#"<virtual-scroller-view style="width: 60; height: 50"/>"#);
        let view = of::<ScrollerView>(&element);
        let ui = bench.show(&element);
        let is_tidy = || {
            assert!(ui.settle());
            let in_container = view.container.children().len();
            assert_eq!(
                view.mounted_rows().len(),
                in_container,
                "none is left behind"
            );
            in_container
        };
        let (weak, kit) = (element.downgrade(), bench.tools.clone());
        let has_moved = Cell::new(false);
        view.set_rows(100, move |index| {
            if index == 1 && !has_moved.replace(true) {
                let element = weak.upgrade().unwrap();
                of::<ScrollerView>(&element).scroll_to_offset(Vec2::new(0.0, 500.0));
            }
            kit.text_row("row")
        });
        assert!(is_tidy() > 0);
        assert!(view.offset().y > 400.0);

        let (weak, kit) = (element.downgrade(), bench.tools.clone());
        view.set_rows(100, move |_| {
            let element = weak.upgrade().unwrap();
            let kit = kit.clone();
            let other = kit.text_row("old");
            of::<ScrollerView>(&element).set_rows(2, move |_| kit.text_row("new"));
            other
        });
        assert_eq!((is_tidy(), view.row_count()), (2, 2));
    }

    #[test]
    fn rows_of_a_fixed_height_are_not_measured() {
        let bench = Bench::new();
        let element = bench.load(
            r#"<virtual-scroller-view style="width: 60; height: 50; virtual-item-height-mode: fixed;
                 virtual-estimated-item-height: 20; virtual-overscan-pixels: 0"/>"#,
        );
        let view = of::<ScrollerView>(&element);
        let kit = bench.tools.clone();
        view.set_rows(10, move |index| kit.text_row(index.to_string().as_str()));
        let ui = bench.show(&element);
        assert_eq!((view.rows_height(), view.mounted_rows().len()), (200.0, 3));
        restyle(&element, "virtual-item-height-mode: variable");
        assert!(ui.settle());
        assert_eq!(view.mounted_rows()[1].1.position().y, 14.0, "9 high now");
    }

    #[test]
    fn heights_are_found_both_ways() {
        let mut heights = VirtualHeightIndex::new(VirtualItemHeightMode::Variable, 4, 10.0);
        assert_eq!((heights.total_height(), heights.offset(9)), (40.0, 40.0));
        assert!(heights.measure(1, 25.0) && !heights.measure(1, 25.0));
        assert!(!heights.measure(4, 1.0) && !heights.measure(0, 10.0));
        let starts: Vec<_> = (0..5).map(|index| heights.offset(index)).collect();
        assert_eq!(starts, [0.0, 10.0, 35.0, 45.0, 55.0]);
        let found = [-1.0, 0.0, 9.9, 10.0, 34.9, 35.0, 54.0, 55.0, 99.0];
        let found = found.map(|offset| heights.index_at(offset));
        assert_eq!(found, [0, 0, 0, 1, 1, 2, 3, 3, 3]);
        assert!(heights.measure(1, -5.0));
        assert_eq!(
            (heights.offset(2), heights.index_at(10.0)),
            (10.0, 2),
            "none of it is left"
        );

        let mut fixed = VirtualHeightIndex::new(VirtualItemHeightMode::Fixed, 4, 0.0);
        assert!(!fixed.measure(0, 9.0) && fixed.total_height() > 0.0);
        let none = VirtualHeightIndex::default();
        assert_eq!(
            (none.is_empty(), none.index_at(5.0), none.total_height()),
            (true, 0, 0.0)
        );
    }

    #[test]
    fn heights_are_what_adding_them_up_gives() {
        let mut rng = Rng::from_seed(7);
        let mut heights = VirtualHeightIndex::new(VirtualItemHeightMode::Variable, 100, 8.0);
        let mut plain = [8.0_f32; 100];
        for _ in 0..500 {
            let (index, height) = (rng.next_u64() as usize % 100, (rng.next_u64() % 40) as f32);
            heights.measure(index, height);
            plain[index] = height;
        }
        let mut start = 0.0;
        for (index, height) in plain.iter().enumerate() {
            assert!((heights.offset(index) - start).abs() < 0.01);
            if *height > 0.0 {
                assert_eq!(heights.index_at(start + height / 2.0), index);
            }
            start += height;
        }
    }

    #[test]
    fn a_step_is_between_two_lengths() {
        assert_eq!(limit_step(0.1, (5.0, 7.0), 200.0), 0.035);
        assert_eq!(limit_step(-0.1, (5.0, 7.0), 10.0), -0.5);
        assert_eq!(limit_step(0.1, (5.0, 7.0), 0.0), 0.0);
        assert_eq!(limit_step(0.1, (5.0, 7.0), -3.0), 0.0);
        assert_eq!(
            (
                part_seen(5.0, 0.0),
                part_seen(5.0, 20.0),
                part_seen(9.0, 3.0)
            ),
            (1.0, 0.25, 1.0)
        );
    }
}
