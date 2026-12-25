//! `Dialog` and `DialogSizeStore` — a box over everything else, with a title, something in it, and buttons.
//!
//! # What survives of 930 lines
//!
//! The dialog itself, all of it: it is layout, a rule for when the focus means it should close, and a
//! window's edges. None of that takes the game. So are the four questions there are ready-made: a text, a
//! notice, one that goes by itself, and yes or no. The 220 lines of `showFileDialog` are
//! [`file_dialog`](super::file_dialog), over the file system this crate does have.
//!
//! In Java the ready-made ones are static and return a `Dialog` for the caller to show. Here they return
//! the element, and showing it is [`Dialog::show`].
//!
//! # Deviations
//!
//! - [`DialogSizeStore`] is a value that is handed to [`Dialog::remember_size`], and not a file everybody
//!   shares. It is JSON, for there is no NBT.
//! - What belongs to a dialog without being in it is held weakly, and is no part of it any more once it is
//!   gone. So nobody has to say so, as `removeExternalElement` does.
//! - A window is no smaller than it can be made by dragging, however small it is asked to be. There would
//!   be nothing to take hold of.
//! - A notice that goes by itself counts ticks against its bar getting stuck, and not milliseconds.

use std::cell::{Cell, RefCell};
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

use glam::Vec2;
use serde_json::{Value, json};
use taffy::{AlignContent, AlignItems, FlexDirection, Position};

use super::super::style::animation::StyleAnimation;
use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, Texture};
use super::super::util::{BorderResize, ResizeHandle, WindowDragHelper};
use super::super::widget::{EventKind, UIElement, UIEvent, WeakUIElement, Widget};
use super::controls::Button;
use super::edit::keys;
use super::keywords::{Horizontal, TextWrap, Vertical};
use super::skin::{self, texture};
use super::text::{Text, TextElement};
use super::text_field::TextField;
use super::{Bindable, Own, Toolkit, method, set_displayed};
use crate::math::Eases;
use crate::utils::animation::Animation;
use crate::utils::data::CompoundTag;
use crate::utils::files::FileUtility;

const FULL: Length = Length::Percent(100.0);
/// `MIN_WINDOW_SIZE` — the smallest a window can be made.
pub const MIN_WINDOW_SIZE: f32 = 50.0;
/// How far in from its edge a window can be grabbed.
const WINDOW_BORDER: f32 = 2.0;
/// `NOTIFICATION_GRACE_MS`, in seconds — how much longer than its bar a notice may be there.
const NOTICE_GRACE: f32 = 0.5;
const TICKS_PER_SECOND: f32 = 20.0;

// ---- sizes ----

/// `DialogSizeStore` — how large the user last made the windows that [remember it](Dialog::remember_size).
/// The default one is not in a file, and lasts as long as it is held.
#[derive(Debug, Default)]
pub struct DialogSizeStore {
    file: Option<PathBuf>,
    sizes: RefCell<CompoundTag>,
}

impl DialogSizeStore {
    /// One that is in a file, which is read now. One that is missing or broken costs the sizes in it.
    pub fn open(file: impl Into<PathBuf>) -> Self {
        let file = file.into();
        let sizes = FileUtility::load_json(&file).unwrap_or_default();
        Self {
            sizes: RefCell::new(sizes),
            file: Some(file),
        }
    }

    /// `get`. No smaller than the user could have made it, whatever the file says.
    pub fn get(&self, key: &str) -> Option<Vec2> {
        let sizes = self.sizes.borrow();
        let size = sizes.get(key)?.as_object()?;
        let side = |name| {
            let side = size.get(name).and_then(Value::as_f64);
            (side.unwrap_or(0.0) as f32).max(MIN_WINDOW_SIZE)
        };
        Some(Vec2::new(side("width"), side("height")))
    }

    /// `put`. Remembered even when it could not be written.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn put(&self, key: &str, size: Vec2) -> io::Result<()> {
        let size = json!({ "width": size.x, "height": size.y });
        let before = self.sizes.borrow_mut().insert(key.to_owned(), size.clone());
        match &self.file {
            Some(file) if before != Some(size) => {
                FileUtility::save_json(file, &*self.sizes.borrow())
            }
            _ => Ok(()),
        }
    }
}

// ---- the dialog ----

/// `Dialog`. It is not displayed anywhere until [`Self::show`].
pub struct Dialog {
    kit: Toolkit,
    own: Own,
    /// `overlay` — the box. The element itself covers all it is in, and keeps the pointer from that.
    pub overlay: UIElement,
    /// `titleBar`.
    pub title_bar: UIElement,
    /// `contentContainer`. What `addContent` adds goes in here.
    pub content: UIElement,
    /// `buttonContainer`. What `addButton` adds goes in here.
    pub buttons: UIElement,
    /// `externalElements`.
    externals: RefCell<Vec<WeakUIElement>>,
    /// `autoClose`.
    closes: Cell<bool>,
    /// `clickOutsideClose`.
    closes_outside: Cell<bool>,
    on_close: RefCell<Option<Rc<dyn Fn()>>>,
    /// Where it opens and how large, in `windowMode`.
    window: Cell<Option<(Vec2, Vec2)>>,
    is_resizing: Cell<bool>,
    /// `resized`.
    is_resized: Cell<bool>,
    /// `sizeKey`, and where that is a key.
    remembered: RefCell<Option<(Rc<DialogSizeStore>, String)>>,
}

impl Dialog {
    /// `new Dialog()`.
    pub fn new(kit: &Toolkit) -> Self {
        let title_bar = kit.part("__dialog_title__");
        let content = kit.part("__dialog_content-container__");
        let buttons = kit.part("__dialog_button-container__");
        for (part, padding, look) in [
            (&title_bar, 5.0, skin::BORDER1_RT1),
            (&content, 4.0, skin::RECT_SOLID),
            (&buttons, 4.0, skin::RECT_SOLID),
        ] {
            let layout = part.layout();
            layout.width(FULL).padding_all(padding).gap_all(2.0);
            layout.align_items(Some(AlignItems::Center));
            part.style().set_background(texture(look));
        }
        title_bar.layout().flex_direction(FlexDirection::Row);
        buttons.layout().flex_direction(FlexDirection::Row);
        for part in [&content, &buttons] {
            part.layout().justify_content(Some(AlignContent::Center));
        }
        let overlay = kit.part("__dialog_overlay__");
        let layout = overlay.layout();
        layout.align_items(Some(AlignItems::Center));
        layout.justify_content(Some(AlignContent::Center));
        layout.width(150.0);
        for part in [&title_bar, &content, &buttons] {
            overlay.add_child(part);
        }
        Self {
            kit: kit.clone(),
            own: Own::default(),
            overlay,
            title_bar,
            content,
            buttons,
            externals: RefCell::default(),
            closes: Cell::new(true),
            closes_outside: Cell::new(false),
            on_close: RefCell::default(),
            window: Cell::new(None),
            is_resizing: Cell::new(false),
            is_resized: Cell::new(false),
            remembered: RefCell::default(),
        }
    }

    // ---- showing and closing ----

    /// `show` — over what is in `parent`, with the focus. A part with nothing in it is left out. False when
    /// it cannot go there.
    pub fn show(&self, parent: &UIElement) -> bool {
        for part in [&self.title_bar, &self.content, &self.buttons] {
            set_displayed(part, !part.children().is_empty());
        }
        let Some(own) = self.own.get().filter(|own| parent.add_child(own)) else {
            return false;
        };
        own.focus();
        true
    }

    /// `close`. False when it is not shown.
    pub fn close(&self) -> bool {
        let is_closed = self.own.get().is_some_and(|own| own.remove_self());
        let listener = self.on_close.borrow().clone();
        if let Some(listener) = listener.filter(|_| is_closed) {
            listener();
        }
        is_closed
    }

    /// `setOnClose`.
    pub fn on_close(&self, listener: impl Fn() + 'static) -> &Self {
        self.on_close.replace(Some(Rc::new(listener)));
        self
    }

    /// `setAutoClose` — whether escape closes it, and the focus going elsewhere.
    pub fn set_auto_close(&self, closes: bool) -> &Self {
        self.closes.set(closes);
        self
    }

    /// `setClickOutsideClose` — whether a press beside the box closes it, if anything does.
    pub fn set_close_outside(&self, closes: bool) -> &Self {
        self.closes_outside.set(closes);
        self
    }

    /// `addExternalElement` — makes something that is displayed elsewhere part of this: a list that drops
    /// down, a menu, another dialog. Going there does not close it.
    pub fn add_external(&self, element: &UIElement) -> &Self {
        let mut externals = self.externals.borrow_mut();
        externals.retain(|element| element.upgrade().is_some());
        externals.push(element.downgrade());
        self
    }

    /// `isInsideDialog` and `isExternalElementInteracted`.
    fn is_about_this(&self, gained: Option<&UIElement>) -> bool {
        let pointer = self.own.get().and_then(|own| own.ui());
        let is_inside = pointer.is_some_and(|ui| self.overlay.is_mouse_over(ui.pointer()));
        let externals = self.externals.borrow();
        let mut externals = externals.iter().filter_map(WeakUIElement::upgrade);
        is_inside
            || externals.any(|element| {
                element.is_self_or_child_hovered()
                    || gained.is_some_and(|gained| element.is_ancestor_of(gained))
            })
    }

    // ---- how it looks ----

    /// `setTitle`, a translation key.
    pub fn set_title(&self, title: impl Into<Text>) -> &Self {
        self.title_bar.clear_children();
        let label = self.kit.element(TextElement::label(&self.kit));
        let style = label.style();
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set(P::HORIZONTAL_ALIGN, Horizontal::Center);
        style.set(P::ADAPTIVE_WIDTH, true);
        if let Some(label) = label.widget::<TextElement>() {
            label.set_text(title);
        }
        self.title_bar.add_child(&label);
        self
    }

    /// `width` — of the box, 150 at first.
    pub fn set_width(&self, width: impl Into<Length>) -> &Self {
        self.overlay.layout().width(width);
        self
    }

    /// `darkenBackground` — of all that is behind it.
    pub fn darken(&self) -> &Self {
        if let Some(own) = self.own.get() {
            own.style().set_background(texture(skin::T_BLACK));
        }
        self
    }

    /// `top` — puts the box at the top, or [`Self::to_bottom`] at the bottom.
    pub fn to_top(&self) -> &Self {
        if let Some(own) = self.own.get() {
            own.layout().justify_content(Some(AlignContent::FlexStart));
            self.overlay.layout().top(10.0);
        }
        self
    }

    /// `bottom`.
    pub fn to_bottom(&self) -> &Self {
        if let Some(own) = self.own.get() {
            own.layout().justify_content(Some(AlignContent::FlexEnd));
            self.overlay.layout().bottom(10.0);
        }
        self
    }

    /// `allowInteraction` — covers no more than the box, so that what is beside it can be used.
    pub fn allow_interaction(&self) -> &Self {
        if let Some(own) = self.own.get() {
            let layout = own.layout();
            layout.width(Length::Auto).height(Length::Auto);
            layout.align_self(Some(AlignItems::Center));
        }
        self
    }

    // ---- a window ----

    /// `windowMode` — makes it a window, to be moved by its title and resized by its edges, that opens with
    /// its corner at a point of the UI. A press beside it closes it.
    pub fn set_window(&self, at: Vec2, size: Vec2) -> &Self {
        let size = size.max(Vec2::splat(MIN_WINDOW_SIZE));
        let was_window = self.window.replace(Some((at, size))).is_some();
        let Some(own) = self.own.get().filter(|_| !was_window) else {
            return self;
        };
        self.closes_outside.set(true);
        let layout = own.layout();
        layout.justify_content(Some(AlignContent::FlexStart));
        layout.align_items(Some(AlignItems::Stretch));
        self.content.layout().flex(Some(1.0));
        let limits = BorderResize {
            border: WINDOW_BORDER,
            min_size: Vec2::splat(MIN_WINDOW_SIZE),
            max_size: Vec2::MAX,
            handles: ResizeHandle::ALL.to_vec(),
        };
        WindowDragHelper::set_drag_move(&self.title_bar, &self.overlay, |_| true, |_| {});
        let (during, after) = (own.downgrade(), own.clone());
        WindowDragHelper::set_border_resize(
            &self.overlay,
            &self.overlay,
            limits,
            |_| true,
            move |_, _| {
                if let Some(own) = during.upgrade()
                    && let Some(dialog) = own.widget::<Self>()
                {
                    dialog.is_resizing.set(true);
                }
                true
            },
            method(&after, |dialog: &Self, _| {
                dialog.is_resizing.set(false);
                dialog.is_resized.set(true);
            }),
        );
        self
    }

    /// `rememberSize` — opens a window as large as the user last made one with this key, and remembers what
    /// is made of it. After [`Self::set_window`].
    pub fn remember_size(&self, store: &Rc<DialogSizeStore>, key: &str) -> &Self {
        if let (Some((at, _)), Some(size)) = (self.window.get(), store.get(key)) {
            self.window.set(Some((at, size)));
        }
        let remembered = (Rc::clone(store), key.to_owned());
        self.remembered.replace(Some(remembered));
        self
    }

    /// Puts a window where it opens, no larger than the screen.
    fn place(&self) {
        let (Some((at, size)), Some(own)) = (self.window.get(), self.own.get()) else {
            return;
        };
        let (Some(parent), Some(ui)) = (own.parent(), own.ui()) else {
            return;
        };
        let at = parent.to_local(at) - parent.position();
        let screen = Vec2::new(ui.screen().width as f32, ui.screen().height as f32);
        // One that was remembered may be from a larger screen.
        let size = size.min(screen);
        let layout = self.overlay.layout();
        layout.left(at.x).top(at.y);
        layout.width(size.x).height(size.y);
    }

    /// `drawBackgroundAdditional` — the arrows to draw at the pointer while it is where the window could be
    /// resized from, and their size.
    pub fn resize_icon(&self) -> Option<(Texture, Vec2)> {
        self.window.get().filter(|_| !self.is_resizing.get())?;
        let at = self.own.get()?.ui()?.pointer();
        let all = &ResizeHandle::ALL;
        let handle = WindowDragHelper::detect_resize_handle(&self.overlay, at, WINDOW_BORDER, all);
        handle.map(ResizeHandle::icon)
    }

    // ---- buttons ----

    /// `addButton`, for a new one that says `text`, a translation key, and calls `run`.
    pub fn add_button(&self, text: &str, class: &str, run: impl Fn() + 'static) -> UIElement {
        let element = self.kit.element(Button::new(&self.kit));
        element.add_class(class);
        if let Some(button) = element.widget::<Button>() {
            button.set_text(text).on_click(move |_| run());
        }
        self.buttons.add_child(&element);
        element
    }

    /// The button that calls `run` and then closes this.
    fn add_closing(&self, text: &str, class: &str, run: impl Fn() + 'static) -> UIElement {
        let own = self.own.get().map(|own| own.downgrade());
        self.add_button(text, class, move || {
            // Held, for `run` may be what closes it.
            let own = own.as_ref().and_then(WeakUIElement::upgrade);
            run();
            if let Some(dialog) = own.as_ref().and_then(UIElement::widget::<Self>) {
                dialog.close();
            }
        })
    }

    /// The button that says "confirm". It closes the dialog, after `run`.
    pub fn add_confirm(&self, run: impl Fn() + 'static) -> UIElement {
        self.add_closing("ldlib.gui.tips.confirm", "__confirm-button__", run)
    }

    /// The one that says "cancel", and only closes it.
    pub fn add_cancel(&self) -> UIElement {
        self.add_closing("ldlib.gui.tips.cancel", "__cancel-button__", || {})
    }

    // ---- questions ----

    /// A new dialog, once it was `set_up`.
    fn made(kit: &Toolkit, set_up: impl FnOnce(&Self)) -> UIElement {
        let element = kit.element(Self::new(kit));
        if let Some(dialog) = element.widget::<Self>() {
            set_up(dialog);
        }
        element
    }

    /// A text that goes on in the next line.
    fn add_info(&self, info: impl Into<Text>) {
        let label = self.kit.element(TextElement::label(&self.kit));
        label.layout().width(FULL);
        label.style().set(P::TEXT_WRAP, TextWrap::Wrap);
        label.style().set(P::ADAPTIVE_HEIGHT, true);
        if let Some(label) = label.widget::<TextElement>() {
            label.set_text(info);
        }
        self.content.add_child(&label);
    }

    /// `stringEditorDialog` — asks for a text, and has `is_right` say which there can be. `result` gets the
    /// last that was right.
    pub fn text(
        kit: &Toolkit,
        title: &str,
        initial: &str,
        is_right: impl Fn(&str) -> bool + 'static,
        result: impl Fn(&str) + 'static,
    ) -> UIElement {
        Self::made(kit, |dialog| {
            dialog.set_title(title);
            let element = kit.element(TextField::new(kit));
            element.layout().width(FULL);
            if let Some(field) = element.widget::<TextField>() {
                field.set_value(initial.to_owned(), false);
                field.set_text_validator(is_right);
            }
            dialog.content.add_child(&element);
            dialog.add_confirm(move || {
                if let Some(field) = element.widget::<TextField>() {
                    result(&field.value());
                }
            });
            dialog.add_cancel();
        })
    }

    /// `showNotification(title, info, onClosed)` — says something. For when it was read,
    /// [`Self::on_close`].
    pub fn notice(kit: &Toolkit, title: &str, info: impl Into<Text>) -> UIElement {
        Self::made(kit, |dialog| {
            dialog.set_title(title).add_info(info);
            dialog.add_confirm(|| {});
        })
    }

    /// `showNotification(info, duration)` — says something at the top of the screen, that is gone after so
    /// many seconds. A bar shows how long that is, and nothing else is kept from the user.
    pub fn passing_notice(kit: &Toolkit, info: impl Into<Text>, seconds: f32) -> UIElement {
        Self::made(kit, |dialog| {
            dialog.add_info(info);
            dialog.to_top().allow_interaction().set_auto_close(false);
            let around = kit.part("__dialog_progress-bg__");
            around.layout().height(2.0).width(FULL);
            let bar = kit.part("__dialog_progress-bar__");
            bar.layout().height(FULL).width(Length::Percent(0.0));
            bar.style().set_background(texture(skin::WHITE));
            bar.mark_as_internal();
            around.add_child(&bar);
            dialog.overlay.add_child_at(&around, 0);

            let Some(own) = dialog.own.get() else {
                return;
            };
            let closing = own.downgrade();
            let run = StyleAnimation::new(Animation {
                duration: seconds,
                delay: 0.0,
                ease: Eases::LINEAR,
            })
            .target(bar.style_bag())
            .frames(
                P::WIDTH,
                [0.0, 100.0].map(|at| (at / 100.0, Length::Percent(at).into())),
            )
            .on_finished(move |_| {
                if let Some(own) = closing.upgrade()
                    && let Some(dialog) = own.widget::<Self>()
                {
                    dialog.close();
                }
            });
            // There is no other way out of this one, no button and no key. So whatever becomes of the bar,
            // the dialog does not stay.
            let ticks = ((seconds + NOTICE_GRACE) * TICKS_PER_SECOND) as u32;
            let left = Rc::new(Cell::new(ticks));
            let count = Rc::clone(&left);
            own.on(EventKind::Added, move |event| {
                count.set(ticks);
                if let Some(ui) = event.current.ui() {
                    run.start(ui.animations());
                }
            });
            own.on(
                EventKind::Tick,
                method(&own, move |dialog: &Self, _| {
                    left.set(left.get().saturating_sub(1));
                    if left.get() == 0 {
                        dialog.close();
                    }
                }),
            );
        })
    }

    /// `showCheckBox` — asks yes or no. For a third answer, `showCancelableCheck`, there is
    /// [`Self::add_cancel`].
    pub fn check(
        kit: &Toolkit,
        title: &str,
        info: impl Into<Text>,
        result: impl Fn(bool) + 'static,
    ) -> UIElement {
        Self::made(kit, |dialog| {
            dialog.set_title(title).add_info(info);
            let result = Rc::new(result);
            let no = Rc::clone(&result);
            dialog.add_confirm(move || result(true));
            let (text, class) = ("ldlib.gui.tips.reject", "__reject-button__");
            dialog.add_closing(text, class, move || no(false));
        })
    }

    // ---- events ----

    /// `onBlur`, for when the focus is neither in here nor comes back.
    fn on_focus_lost(&self, event: &mut UIEvent) {
        if self.closes.get() && !self.is_about_this(event.related.as_ref()) {
            self.close();
        }
    }

    /// `mouseDown`.
    fn on_mouse_down(&self, event: &mut UIEvent) {
        let is_outside = !self.overlay.is_self_or_child_hovered() && !self.is_about_this(None);
        if self.closes_outside.get() && self.closes.get() && is_outside {
            self.close();
            event.stop_propagation();
        }
    }
}

impl Widget for Dialog {
    fn element_name(&self) -> &str {
        "dialog"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.set_enforce_focus(method(element, Self::on_focus_lost));
        let layout = element.layout();
        layout.position_type(Position::Absolute);
        layout.width(FULL).height(FULL);
        layout.justify_content(Some(AlignContent::Center));
        layout.align_items(Some(AlignItems::Center));
        element.style().set_z_index(1);
        element.add_child(&self.overlay);

        element.stop_interaction_events();
        element.on(EventKind::MouseDown, method(element, Self::on_mouse_down));
        element.on(
            EventKind::KeyDown,
            method(element, |own: &Self, event| {
                if own.closes.get() && event.key_code == keys::ESCAPE {
                    own.close();
                    event.stop_propagation();
                }
            }),
        );
        element.on(
            EventKind::Added,
            method(element, |own: &Self, _| own.place()),
        );
        element.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, _| {
                if own.window.get().is_some() {
                    own.overlay.adapt_position_to_screen();
                }
            }),
        );
        element.on(
            EventKind::Removed,
            method(element, |own: &Self, _| {
                let remembered = own.remembered.borrow().clone();
                if let Some((store, key)) = remembered.filter(|_| own.is_resized.get()) {
                    // Java logs a warning. Until the game ends it is remembered all the same.
                    let _ = store.put(&key, own.overlay.size());
                }
            }),
        );
    }

    fn content_host(&self, _: &UIElement) -> UIElement {
        self.content.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use super::super::fixture::{Bench, NONE, click, drag, of};
    use super::*;
    use crate::gui::ui::widget::ModularUI;
    use crate::math::Size;
    use crate::utils::scope::Scope;

    /// A UI of 300 by 200 with a button behind whatever is shown.
    fn screen(bench: &Bench) -> (UIElement, ModularUI) {
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        let field = bench.load(r#"<text-field id="behind" style="width: 40"/>"#);
        root.add_child(&field);
        let ui = bench.kit.run(&root, 300, 200, "");
        field.focus();
        (field, ui)
    }

    fn show<'a>(ui: &ModularUI, element: &'a UIElement) -> &'a Dialog {
        assert!(of::<Dialog>(element).show(ui.root()));
        ui.settle();
        of(element)
    }

    fn press(ui: &ModularUI, element: &UIElement) {
        let at = element.position() + element.size() / 2.0;
        click(ui, at.x, at.y);
    }

    fn part(element: &UIElement, selector: &str) -> UIElement {
        element.select(selector).remove(0)
    }

    type Log<T> = Rc<RefCell<Vec<T>>>;

    fn log<T: 'static>(log: &Log<T>) -> impl Fn(T) + 'static + use<T> {
        let log = Rc::clone(log);
        move |line| log.borrow_mut().push(line)
    }

    #[test]
    fn a_text_is_asked_for_and_given_once_confirmed() {
        let bench = Bench::new();
        let (_, ui) = screen(&bench);
        let given: Log<String> = Log::default();
        let ask = || {
            let give = log(&given);
            let is_right = |text: &str| !text.is_empty();
            let result = move |text: &str| give(text.to_owned());
            Dialog::text(&bench.tools, "title", "old", is_right, result)
        };
        let element = ask();
        let dialog = show(&ui, &element);
        assert_eq!(dialog.overlay.size().x, 150.0);
        let middle = dialog.overlay.position() + dialog.overlay.size() / 2.0;
        assert_eq!(middle, Vec2::new(150.0, 100.0));
        let field = part(&element, "text-field");
        assert!(element.is_focused());
        press(&ui, &field);
        of::<TextField>(&field).select(0, 9).insert("new");
        press(&ui, &part(&element, ".__confirm-button__"));
        assert_eq!((given.take(), element.parent()), (vec!["new".into()], None));

        let element = ask();
        show(&ui, &element);
        press(&ui, &part(&element, ".__cancel-button__"));
        assert_eq!((given.take().len(), element.parent()), (0, None));
    }

    #[test]
    fn it_closes_by_escape_and_by_going_elsewhere_unless_told_not_to() {
        let bench = Bench::new();
        let (behind, ui) = screen(&bench);
        let closed: Log<()> = Log::default();
        let make = |closes: bool| {
            let element = Dialog::notice(&bench.tools, "title", "info");
            let closed = log(&closed);
            let dialog = show(&ui, &element);
            dialog.on_close(move || closed(())).set_auto_close(closes);
            element
        };
        let element = make(true);
        ui.key_pressed(65, 0, NONE);
        assert!(element.parent().is_some());
        ui.key_pressed(keys::ESCAPE, 0, NONE);
        assert_eq!((element.parent(), closed.take().len()), (None, 1));
        assert!(!of::<Dialog>(&element).close(), "it is closed");
        assert_eq!(closed.take().len(), 0);

        let element = make(true);
        ui.mouse_moved(Vec2::new(5.0, 195.0));
        behind.focus();
        assert_eq!(element.parent(), None);

        let element = make(false);
        ui.key_pressed(keys::ESCAPE, 0, NONE);
        behind.focus();
        click(&ui, 5.0, 195.0);
        assert!(element.parent().is_some());
        // It covers what is behind it.
        click(&ui, 5.0, 5.0);
        assert!(!behind.is_focused());
        press(&ui, &part(&element, ".__confirm-button__"));
        assert_eq!(element.parent(), None);
    }

    #[test]
    fn a_press_beside_it_closes_it_when_that_is_wanted() {
        let bench = Bench::new();
        let (_, ui) = screen(&bench);
        let element = Dialog::notice(&bench.tools, "title", "info");
        let dialog = show(&ui, &element);
        click(&ui, 5.0, 195.0);
        assert!(element.parent().is_some());
        dialog.set_close_outside(true);
        press(&ui, &dialog.title_bar);
        assert!(element.parent().is_some());

        // Something that belongs to it, wherever that is.
        let other = bench.kit.element(
            "",
            "position: absolute; width: 20; height: 20; left: 0; top: 180; z-index: 5",
        );
        ui.root().add_child(&other);
        ui.settle();
        dialog.add_external(&other);
        other.set_focusable(true);
        click(&ui, 5.0, 195.0);
        assert!(element.parent().is_some() && other.is_focused());
        other.remove_self();
        element.focus();
        click(&ui, 5.0, 195.0);
        assert!(element.parent().is_none());
    }

    #[test]
    fn yes_and_no_are_told_apart() {
        let bench = Bench::new();
        let (_, ui) = screen(&bench);
        let answers: Log<bool> = Log::default();
        for class in [
            ".__confirm-button__",
            ".__reject-button__",
            ".__cancel-button__",
        ] {
            let element = Dialog::check(&bench.tools, "title", "sure?", log(&answers));
            of::<Dialog>(&element).add_cancel();
            show(&ui, &element);
            press(&ui, &part(&element, class));
            assert_eq!(element.parent(), None, "{class}");
        }
        assert_eq!(answers.take(), [true, false]);
    }

    #[test]
    fn a_passing_notice_goes_by_itself() {
        let bench = Bench::new();
        let (behind, ui) = screen(&bench);
        let element = Dialog::passing_notice(&bench.tools, "saved", 2.0);
        let start = Instant::now();
        let dialog = show(&ui, &element);
        assert!(!dialog.title_bar.is_displayed() && !dialog.buttons.is_displayed());
        assert_eq!(dialog.overlay.position().y, 10.0);
        // What is beside it can be used.
        press(&ui, &behind);
        assert!(behind.is_focused() && element.parent().is_some());
        let bar = part(&element, ".__dialog_progress-bar__");
        ui.frame(start);
        ui.frame(start + Duration::from_secs(1));
        let half = bar.size().x;
        assert!((60.0..90.0).contains(&half), "{half}");
        ui.frame(start + Duration::from_secs(3));
        assert_eq!(element.parent(), None);

        // Without a frame, only ticks.
        let element = Dialog::passing_notice(&bench.tools, "saved", 1.0);
        show(&ui, &element);
        for _ in 0..29 {
            ui.tick();
        }
        assert!(element.parent().is_some());
        ui.tick();
        assert_eq!(element.parent(), None);
        // Shown again, it is there as long again.
        show(&ui, &element);
        ui.tick();
        assert!(element.parent().is_some());
    }

    /// A window with something in it.
    fn window(bench: &Bench, at: Vec2, size: Vec2) -> UIElement {
        Dialog::made(&bench.tools, |dialog| {
            dialog.set_title("title").add_info("info");
            dialog.set_window(at, size);
        })
    }

    #[test]
    fn a_window_remembers_what_the_user_made_of_it() {
        let dir = std::env::temp_dir().join(format!("ldlib2-dialog-{}", std::process::id()));
        let remove = dir.clone();
        let _scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        let file = dir.join("editor_layouts").join("dialog_sizes.json");
        let bench = Bench::new();
        let (_, ui) = screen(&bench);
        let store = Rc::new(DialogSizeStore::open(&file));
        let open = |store: &Rc<DialogSizeStore>, key: &str| {
            let element = window(&bench, Vec2::new(20.0, 10.0), Vec2::new(100.0, 80.0));
            of::<Dialog>(&element).remember_size(store, key);
            show(&ui, &element);
            element
        };
        let element = open(&store, "tags");
        let dialog = of::<Dialog>(&element);
        assert_eq!(dialog.overlay.position(), Vec2::new(20.0, 10.0));
        assert_eq!(dialog.overlay.size(), Vec2::new(100.0, 80.0));
        // Moving it is not resizing it.
        drag(&ui, (60.0, 14.0), (65.0, 24.0));
        assert_eq!(dialog.overlay.position(), Vec2::new(25.0, 20.0));
        dialog.close();
        assert_eq!((store.get("tags"), file.exists()), (None, false));

        let element = open(&store, "tags");
        let dialog = of::<Dialog>(&element);
        ui.mouse_moved(Vec2::new(119.0, 89.0));
        assert!(dialog.resize_icon().is_some());
        ui.mouse_moved(Vec2::new(60.0, 50.0));
        assert!(dialog.resize_icon().is_none());
        drag(&ui, (119.0, 89.0), (149.0, 69.0));
        assert_eq!(dialog.overlay.size(), Vec2::new(130.0, 60.0));
        dialog.close();

        // By way of the file, in another session.
        let again = Rc::new(DialogSizeStore::open(&file));
        assert_eq!(again.get("tags"), Some(Vec2::new(130.0, 60.0)));
        assert_eq!(again.get("other"), None);
        let element = open(&again, "tags");
        assert_eq!(
            of::<Dialog>(&element).overlay.size(),
            Vec2::new(130.0, 60.0)
        );
        of::<Dialog>(&element).close();
        let element = open(&again, "other");
        assert_eq!(
            of::<Dialog>(&element).overlay.size(),
            Vec2::new(100.0, 80.0)
        );

        fs::write(&file, r#"{"tags": {"width": -3}, "odd": 5}"#).unwrap();
        let broken = DialogSizeStore::open(&file);
        assert_eq!(broken.get("tags"), Some(Vec2::splat(MIN_WINDOW_SIZE)));
        assert_eq!(broken.get("odd"), None);
        fs::write(&file, "{").unwrap();
        assert_eq!(DialogSizeStore::open(&file).get("tags"), None);
        // One that cannot be written is remembered all the same.
        let nowhere = DialogSizeStore::open(&dir);
        assert!(nowhere.put("tags", Vec2::splat(70.0)).is_err());
        assert_eq!(nowhere.get("tags"), Some(Vec2::splat(70.0)));
    }

    #[test]
    fn a_window_fits_the_screen_whatever_size_it_is_asked_to_be() {
        let bench = Bench::new();
        let (_, ui) = screen(&bench);
        let element = window(&bench, Vec2::new(280.0, 190.0), Vec2::ZERO);
        let dialog = show(&ui, &element);
        assert_eq!(dialog.overlay.size(), Vec2::splat(MIN_WINDOW_SIZE));
        assert_eq!(dialog.overlay.position(), Vec2::new(250.0, 150.0));
        dialog.close();
        let element = window(&bench, Vec2::splat(-50.0), Vec2::splat(9000.0));
        let dialog = show(&ui, &element);
        assert_eq!(dialog.overlay.size(), Vec2::new(300.0, 200.0));
        assert_eq!(dialog.overlay.position(), Vec2::ZERO);
        dialog.close();

        // On a screen without any room at all.
        ui.init(Size::ZERO);
        let element = window(&bench, Vec2::ZERO, Vec2::splat(100.0));
        let dialog = show(&ui, &element);
        assert_eq!(dialog.overlay.size(), Vec2::ZERO);
        assert!(ui.settle());
        ui.tick();
        assert!(dialog.close());

        let element = window(&bench, Vec2::ZERO, Vec2::splat(100.0));
        let bare = bench.kit.element("", "width: 5");
        assert!(of::<Dialog>(&element).show(&bare), "outside a UI");
        assert!(!of::<Dialog>(&element).show(&element), "in itself");
    }

    #[test]
    fn a_dialog_with_nothing_in_it_is_nothing_but_there() {
        let bench = Bench::new();
        let (_, ui) = screen(&bench);
        let element = bench.tools.element(Dialog::new(&bench.tools));
        let dialog = show(&ui, &element);
        assert_eq!(dialog.overlay.size(), Vec2::new(150.0, 0.0));
        dialog.darken().to_bottom();
        ui.settle();
        assert_eq!(dialog.overlay.position().y, 190.0);
        assert_eq!(element.style().background(), texture(skin::T_BLACK));
        ui.key_pressed(keys::ESCAPE, 0, NONE);
        assert_eq!(element.parent(), None);
    }
}
