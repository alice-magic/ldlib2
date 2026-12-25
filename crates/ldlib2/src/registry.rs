//! `com.lowdragmc.lowdraglib2.registry` — things by their name.
//!
//! In Java a class says of itself, with `@LDLRegister`, which registry it is to be in and what it is called
//! there. `AutoRegistry` goes through every class of every mod for those, makes something of each by
//! reflection, and `LDLRegistry.REGISTERED` is a static map to find a registry again.
//!
//! Without reflection the annotation is a value, [`LDLRegister`], and it is given to the registry with the
//! thing it is about. That leaves this of the package:
//!
//! | Java | Here |
//! |---|---|
//! | `LDLRegistry.String`, `LDLRegistry.RL` | [`LDLRegistry`]. An id is a text in this crate, so the two are one |
//! | `AutoRegistry`, `LDLibRegister`, `LDLibRegisterClient` | [`LDLRegistry::auto_register`]: the filter, and the order by priority |
//! | `@LDLRegister`, `@LDLRegisterClient` | [`LDLRegister`]. What is only for a client is in a registry only a client has |
//! | `RegistrationEnvironment` | [`RegistrationEnvironment`] |
//! | `ILDLRegister`, `ILDLRegisterClient` | [`LDLRegister::translation_key`], and [`LDLRegistry::name_of`] |
//! | `AutoRegistry.Holder` | the [`LDLRegister`] and the value, which [`LDLRegistry::iter`] gives |
//! | the codecs, `saveToNBT`, `writeBuf` and what reads them | [`LDLRegistry::save`] and [`LDLRegistry::load`]. [`wire`](crate::syncdata::wire) writes such a value to a stream |
//!
//! The registries of this library do more than find something by its name, and are types of their own where
//! that is needed. [`core`](crate::core) says which is where. This one is for the plain case, and for mods.
//!
//! # What was dropped
//!
//! - `REGISTERED`. A registry is a field of whatever has it.
//! - `noArgsInstance`, `noArgsCreator` and `oneArgCreator`: a closure that calls the constructor.
//! - `manual()`, which is deprecated for [`RegistrationEnvironment::Manual`].
//!
//! # Deviations
//!
//! - Freezing a registry twice is no error.
//! - Registering a second name for a value is none either. [`LDLRegistry::name_of`] gives the first.
//! - A value that is in no registry saves as nothing. `saveToNBT` makes an empty compound of it, for which
//!   `loadFromNBT` looks up the name `{}`.

use std::error::Error;
use std::fmt;

use serde_json::Value;

use crate::core::Platform;

/// `RegistrationEnvironment` — for whom something is registered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RegistrationEnvironment {
    /// Everybody.
    #[default]
    Always,
    /// Who works on a mod.
    DevOnly,
    /// Who does not.
    ProductionOnly,
    /// Nobody, unless it is registered with [`LDLRegistry::register`].
    Manual,
}

impl RegistrationEnvironment {
    /// `shouldRegister`.
    pub fn should_register(self, is_developing: bool) -> bool {
        match self {
            Self::Always => true,
            Self::DevOnly => is_developing,
            Self::ProductionOnly => !is_developing,
            Self::Manual => false,
        }
    }
}

/// `@LDLRegister` — what something that is registered says of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LDLRegister {
    /// `name`, which nothing else in the registry has.
    pub name: String,
    /// `group` — what it belongs to. May be empty.
    pub group: String,
    /// `modID` — the mod it needs. Empty for none.
    pub mod_id: String,
    /// `priority`. The highest is first.
    pub priority: i32,
    /// `environment`.
    pub environment: RegistrationEnvironment,
}

impl LDLRegister {
    /// Only a name, and all else as the annotation has it by default.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// `getTranslateKey`.
    pub fn translation_key(&self) -> String {
        if self.group.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.group, self.name)
        }
    }

    /// The annotation filter of `LDLibRegister` — whether it is for this game.
    pub fn is_for(&self, platform: &(impl Platform + ?Sized)) -> bool {
        let has_mod = self.mod_id.is_empty() || platform.is_mod_loaded(&self.mod_id);
        has_mod && self.environment.should_register(platform.is_developing())
    }
}

/// Why something was not registered, for which Java throws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// `has been frozen`. The registry is in it.
    Frozen(String),
    /// `contains key already`. The registry and the name are in it.
    Taken(String, String),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Frozen(registry) => write!(f, "registry {registry} has been frozen"),
            Self::Taken(registry, name) => write!(f, "registry {registry} has {name:?} already"),
        }
    }
}

impl Error for RegistryError {}

/// `LDLRegistry` — values by their name, the one with the highest priority first.
#[derive(Clone, Debug)]
pub struct LDLRegistry<V> {
    id: String,
    entries: Vec<(LDLRegister, V)>,
    is_frozen: bool,
    missing: Option<String>,
}

impl<V> LDLRegistry<V> {
    /// An empty one, called `id`.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            entries: Vec::new(),
            is_frozen: false,
            missing: None,
        }
    }

    /// `getRegistryName`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// `freeze` and `unfreeze` — whether it stays as it is.
    pub fn set_frozen(&mut self, is_frozen: bool) {
        self.is_frozen = is_frozen;
    }

    /// `isFrozen`.
    pub fn is_frozen(&self) -> bool {
        self.is_frozen
    }

    /// `setMissingKey` — the name that [`save`](Self::save) writes when there is no value.
    pub fn set_missing(&mut self, name: impl Into<String>) {
        self.missing = Some(name.into());
    }

    /// Of two with the same priority, the one that came first stays first.
    fn insert(&mut self, register: LDLRegister, value: V) {
        let is_before = |(other, _): &(LDLRegister, V)| other.priority >= register.priority;
        let index = self.entries.partition_point(is_before);
        self.entries.insert(index, (register, value));
    }

    fn check_open(&self) -> Result<(), RegistryError> {
        if self.is_frozen {
            return Err(RegistryError::Frozen(self.id.clone()));
        }
        Ok(())
    }

    /// `register` — whatever it says about where it wants to be.
    ///
    /// # Errors
    ///
    /// When the registry is frozen, or the name taken.
    pub fn register(&mut self, register: LDLRegister, value: V) -> Result<(), RegistryError> {
        self.check_open()?;
        if self.get(&register.name).is_some() {
            return Err(RegistryError::Taken(self.id.clone(), register.name));
        }
        self.insert(register, value);
        Ok(())
    }

    /// `autoRegister` — [`register`](Self::register), if it [is for this game](LDLRegister::is_for). Returns
    /// whether it is.
    ///
    /// # Errors
    ///
    /// Those of `register`.
    pub fn auto_register(
        &mut self,
        platform: &(impl Platform + ?Sized),
        register: LDLRegister,
        value: V,
    ) -> Result<bool, RegistryError> {
        let is_for = register.is_for(platform);
        if is_for {
            self.register(register, value)?;
        }
        Ok(is_for)
    }

    /// `registerOrOverride`, and `replace`, which is the same with a warning. Returns the value that had the
    /// name.
    ///
    /// # Errors
    ///
    /// When the registry is frozen.
    pub fn replace(&mut self, register: LDLRegister, value: V) -> Result<Option<V>, RegistryError> {
        self.check_open()?;
        let old = self.remove(&register.name)?;
        self.insert(register, value);
        Ok(old)
    }

    /// `remove`.
    ///
    /// # Errors
    ///
    /// When the registry is frozen. Java removes it all the same.
    pub fn remove(&mut self, name: &str) -> Result<Option<V>, RegistryError> {
        self.check_open()?;
        let index = self.entries.iter().position(|(own, _)| own.name == name);
        Ok(index.map(|index| self.entries.remove(index).1))
    }

    /// `get`.
    pub fn get(&self, name: &str) -> Option<&V> {
        let entry = self.entries.iter().find(|(own, _)| own.name == name);
        entry.map(|(_, value)| value)
    }

    /// `getKey`.
    pub fn name_of(&self, value: &V) -> Option<&str>
    where
        V: PartialEq,
    {
        let entry = self.entries.iter().find(|(_, own)| own == value);
        entry.map(|(register, _)| register.name.as_str())
    }

    /// `iterator` and `entries`.
    pub fn iter(&self) -> impl Iterator<Item = (&LDLRegister, &V)> {
        self.entries
            .iter()
            .map(|(register, value)| (register, value))
    }

    /// `keys`.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.iter().map(|(register, _)| register.name.as_str())
    }

    /// How many there are.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `optionalCodec().encodeStart` — the name of the value, or the [missing one](Self::set_missing) for none.
    /// `None` when there is no name to write.
    pub fn save(&self, value: Option<&V>) -> Option<Value>
    where
        V: PartialEq,
    {
        let name = match value {
            Some(value) => self.name_of(value),
            None => self.missing.as_deref(),
        };
        name.map(Value::from)
    }

    /// `codec().parse` and `optionalCodec().parse` — what [`save`](Self::save) wrote. `None` for a name nothing
    /// has.
    pub fn load(&self, saved: &Value) -> Option<&V> {
        self.get(saved.as_str()?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A game with the mod `jei`.
    struct TestPlatform {
        is_developing: bool,
    }

    impl Platform for TestPlatform {
        fn is_developing(&self) -> bool {
            self.is_developing
        }

        fn is_mod_loaded(&self, mod_id: &str) -> bool {
            mod_id == "jei"
        }
    }

    fn names<V>(registry: &LDLRegistry<V>) -> Vec<&str> {
        registry.names().collect()
    }

    #[test]
    fn an_empty_registry_has_nothing_and_saves_nothing() {
        let mut registry = LDLRegistry::<i32>::new("test:empty");
        assert!(registry.is_empty());
        assert_eq!(names(&registry), [""; 0]);
        assert_eq!((registry.get("a"), registry.name_of(&1)), (None, None));
        assert_eq!(registry.remove("a"), Ok(None));
        assert_eq!((registry.save(None), registry.save(Some(&1))), (None, None));
        for saved in [json!("a"), json!({}), json!(null)] {
            assert_eq!(registry.load(&saved), None);
        }
    }

    #[test]
    fn what_is_registered_depends_on_who_plays() {
        use RegistrationEnvironment::{Always, DevOnly, Manual, ProductionOnly};
        let registered = |is_developing| {
            let mut registry = LDLRegistry::new("test:environment");
            for environment in [Always, DevOnly, ProductionOnly, Manual] {
                let register = LDLRegister {
                    environment,
                    ..LDLRegister::new(format!("{environment:?}"))
                };
                let platform = TestPlatform { is_developing };
                registry.auto_register(&platform, register, ()).unwrap();
            }
            names(&registry).join(" ")
        };
        assert_eq!(registered(true), "Always DevOnly");
        assert_eq!(registered(false), "Always ProductionOnly");
    }

    #[test]
    fn what_needs_a_mod_waits_for_it() {
        let mut registry = LDLRegistry::new("test:mods");
        let platform = TestPlatform {
            is_developing: false,
        };
        let mut add = |mod_id: &str| {
            let register = LDLRegister {
                mod_id: mod_id.to_owned(),
                ..LDLRegister::new(format!("for {mod_id}"))
            };
            registry.auto_register(&platform, register, ())
        };
        assert_eq!(
            [add(""), add("jei"), add("emi")],
            [Ok(true), Ok(true), Ok(false)]
        );
        assert_eq!(names(&registry), ["for ", "for jei"]);
    }

    #[test]
    fn the_highest_priority_is_first_and_equals_stay_in_order() {
        let mut registry = LDLRegistry::new("test:order");
        for (name, priority) in [("a", 0), ("b", 5), ("c", 0), ("d", -1), ("e", 5)] {
            let register = LDLRegister {
                priority,
                ..LDLRegister::new(name)
            };
            registry.register(register, priority).unwrap();
        }
        assert_eq!(names(&registry), ["b", "e", "a", "c", "d"]);
        // The first of the two that are 5.
        assert_eq!(registry.name_of(&5), Some("b"));
    }

    #[test]
    fn a_name_is_taken_once_and_a_frozen_registry_stays() {
        let mut registry = LDLRegistry::new("test:one");
        registry.register(LDLRegister::new("a"), 1).unwrap();
        let taken = RegistryError::Taken("test:one".to_owned(), "a".to_owned());
        assert_eq!(taken.to_string(), "registry test:one has \"a\" already");
        assert_eq!(registry.register(LDLRegister::new("a"), 2), Err(taken));
        assert_eq!(registry.replace(LDLRegister::new("a"), 3), Ok(Some(1)));

        registry.set_frozen(true);
        let frozen = RegistryError::Frozen("test:one".to_owned());
        assert_eq!(
            registry.register(LDLRegister::new("b"), 2),
            Err(frozen.clone())
        );
        assert_eq!(
            registry.replace(LDLRegister::new("a"), 4),
            Err(frozen.clone())
        );
        assert_eq!(registry.remove("a"), Err(frozen));
        assert_eq!((registry.get("a"), registry.len()), (Some(&3), 1));
        registry.set_frozen(false);
        assert_eq!(registry.remove("a"), Ok(Some(3)));
        assert!(registry.is_empty());
    }

    #[test]
    fn a_value_is_saved_as_its_name() {
        let mut registry = LDLRegistry::new("test:saved");
        registry
            .register(LDLRegister::new("red"), 0xff0000)
            .unwrap();
        registry.set_missing("none");
        let saved = registry.save(Some(&0xff0000));
        assert_eq!(saved, Some(json!("red")));
        assert_eq!(registry.load(&json!("red")), Some(&0xff0000));
        assert_eq!(registry.save(None), Some(json!("none")));
        assert_eq!(registry.load(&json!("none")), None);
        assert_eq!(registry.save(Some(&7)), None, "it has no name");
    }

    #[test]
    fn a_translation_key_has_the_group_if_there_is_one() {
        let plain = LDLRegister::new("button");
        assert_eq!(plain.translation_key(), "button");
        let group = "basic".to_owned();
        let grouped = LDLRegister { group, ..plain };
        assert_eq!(grouped.translation_key(), "basic.button");
    }
}
