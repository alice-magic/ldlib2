//! `gui.sync.bindings` — what a synced value is bound to: a place to read it from and write it to, and a widget
//! that shows it.
//!
//! | Java | Here |
//! |---|---|
//! | `SyncStrategy` | [`SyncStrategy`] |
//! | `IDataSource` with `EMPTY` and `Simple` | [`DataSource`] |
//! | `IBinding` | nothing of its own. [`SimpleBinding`] is the only one there is |
//! | `IBindable` | [`bind`] and [`unbind`], for any [`Bindable`] widget |
//! | `IDataProvider`, and `ITickable` for those that are asked with every tick | [`DataProvider`] |
//! | `IDataConsumer` | [`bind_data_source`]. The subscription it returns is `unbindDataSource` |
//! | `IObservable`, `IObserver` | [`Bindable::on_change`], which had taken their place already |
//! | `IDataBindingHolder` | nothing. It holds either a binding or a source, and nobody has one |
//!
//! `getBoundDataSources` and `getBoundObservers` are for a recipe viewer to pause a [`ScrollDataSource`] while the
//! pointer is over it. Whoever makes one of those has it, and can do that.
//!
//! [`ScrollDataSource`]: super::ScrollDataSource

use std::rc::Rc;

use super::binding_impl::SimpleBinding;
use super::value::SyncData;
use crate::gui::ui::elements::Bindable;
use crate::gui::ui::widget::{EventKind, UIElement};
use crate::syncdata::Subscription;

/// `SyncStrategy` — when a value goes one way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncStrategy {
    /// `NONE` — never.
    None,
    /// `CHANGED_PERIODIC` — with the next tick after it changed.
    #[default]
    ChangedPeriodic,
    /// `ALWAYS` — with every tick, whether it changed or not.
    Always,
}

impl SyncStrategy {
    /// `doSync`.
    pub fn does_sync(self) -> bool {
        self != Self::None
    }
}

/// `Supplier<T>`, with `None` when what it asks is gone.
pub(super) type Getter<T> = Rc<dyn Fn() -> Option<T>>;
/// `Consumer<T>`.
pub(super) type Setter<T> = Rc<dyn Fn(T)>;

/// `IDataSource<T>` — where a value is, on one side.
///
/// Java has nulls for what is missing: the empty source gives one, and `Suppliers.nul()` stands in for a getter.
/// Here either half may be missing. Without a getter there is no value, which is not to say that it is null.
pub struct DataSource<T> {
    pub(super) get: Option<Getter<T>>,
    pub(super) set: Option<Setter<T>>,
}

impl<T> Default for DataSource<T> {
    /// `IDataSource.empty()`.
    fn default() -> Self {
        Self {
            get: None,
            set: None,
        }
    }
}

impl<T> Clone for DataSource<T> {
    fn clone(&self) -> Self {
        Self {
            get: self.get.clone(),
            set: self.set.clone(),
        }
    }
}

impl<T> DataSource<T> {
    /// `IDataSource.of(setter, getter)`.
    pub fn new(get: impl Fn() -> T + 'static, set: impl Fn(T) + 'static) -> Self {
        Self {
            get: Some(Rc::new(move || Some(get()))),
            set: Some(Rc::new(set)),
        }
    }

    /// `== IDataSource.empty()`.
    pub fn is_empty(&self) -> bool {
        self.get.is_none() && self.set.is_none()
    }

    /// `getValue`. `None` when it cannot be read.
    pub fn get(&self) -> Option<T> {
        self.get.as_ref().and_then(|get| get())
    }

    /// `setValue`. Does nothing when it cannot be written.
    pub fn set(&self, value: T) {
        if let Some(set) = &self.set {
            set(value);
        }
    }
}

/// `IBindable.bind` — has `element` show the value of `binding`, and on the client be where it comes from, unless
/// the [builder](super::DataBindingBuilder::remote_setter) was given something else for that. False when `element`
/// is not a `W`.
pub fn bind<W: Bindable>(element: &UIElement, binding: &SimpleBinding<W::Value>) -> bool
where
    W::Value: SyncData,
{
    if element.widget::<W>().is_none() {
        return false;
    }
    let (read, write) = (element.downgrade(), element.downgrade());
    binding.bind_to(element, || DataSource {
        get: Some(Rc::new(move || {
            Some(read.upgrade()?.widget::<W>()?.value())
        })),
        set: Some(Rc::new(move |value| {
            let element = write.upgrade();
            if let Some(widget) = element.as_ref().and_then(UIElement::widget::<W>) {
                widget.set_value(value, true);
            }
        })),
    });
    element.add_sync_value(binding.sync_value());
    true
}

/// `IBindable.unbind`.
pub fn unbind<T: SyncData>(element: &UIElement, binding: &SimpleBinding<T>) {
    binding.unbind_from(element);
    element.remove_sync_value(binding.sync_value());
}

/// `IDataProvider<T>` — a value that says when it changes. On one side: nothing of this is sent.
pub trait DataProvider<T> {
    /// `registerListener`.
    fn on_change(&self, listener: Rc<dyn Fn(&T)>) -> Subscription;

    /// `getValue`. `None` when there is none.
    fn value(&self) -> Option<T>;

    /// `ITickable.tick`, for one that has to look whether it changed.
    fn tick(&self) {}
}

/// `bindDataSource` — has the widget show what `provider` has, now and whenever that changes, and ticks it with
/// the element. What a user does to the widget meanwhile stands. `None` when `element` is not a `W`.
///
/// For a closure that is asked with every tick, [`bind_source`](crate::gui::ui::elements::bind_source) is shorter.
pub fn bind_data_source<W: Bindable>(
    element: &UIElement,
    provider: Rc<dyn DataProvider<W::Value>>,
) -> Option<Subscription> {
    let widget = element.widget::<W>()?;
    let shown = element.downgrade();
    let subscription = provider.on_change(Rc::new(move |value| {
        let element = shown.upgrade();
        if let Some(widget) = element.as_ref().and_then(UIElement::widget::<W>) {
            widget.set_value(value.clone(), true);
        }
    }));
    if let Some(value) = provider.value() {
        widget.set_value(value, true);
    }
    let ticks = element.on(EventKind::Tick, move |_| provider.tick());
    Some(subscription.and_then(ticks))
}
