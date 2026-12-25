//! `gui.sync.IUISyncManagerHolder` — whatever has a UI that is synced: a menu, in Java.
//!
//! **Deviation.** Without a manager Java writes nothing, and reads nothing. When only the client is without one, what
//! follows in the packet is read from the wrong place. Here a side without a manager writes that there are no values,
//! and passes over those it is sent.

use super::manager::{SyncError, UISyncManager, skip_pack, write_empty_pack};
use crate::gui::ui::widget::ModularUI;
use crate::syncdata::{Reader, Writer};

/// `IUISyncManagerHolder`.
pub trait UISyncManagerHolder {
    /// `getSyncManager`. `None` while there is no UI.
    fn sync_manager(&self) -> Option<UISyncManager>;

    /// `writeInitialData` — [the snapshot](UISyncManager::write_initial_data), into the packet that opens the UI.
    fn write_initial_data(&self, writer: &mut Writer) {
        match self.sync_manager() {
            Some(manager) => manager.write_initial_data(writer),
            None => write_empty_pack(writer),
        }
    }

    /// `readInitialData`. Returns what of it could not be used.
    #[must_use = "Java logs these"]
    fn read_initial_data(&self, reader: &mut Reader<'_>) -> Vec<SyncError> {
        match self.sync_manager() {
            Some(manager) => manager.read_initial_data(reader),
            None => {
                skip_pack(reader);
                Vec::new()
            }
        }
    }
}

/// The one half of `IModularUIHolder` that is not about a menu.
impl UISyncManagerHolder for ModularUI {
    fn sync_manager(&self) -> Option<UISyncManager> {
        Some(ModularUI::sync_manager(self).clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::sync::SyncValue;

    struct Menu(Option<UISyncManager>);

    impl UISyncManagerHolder for Menu {
        fn sync_manager(&self) -> Option<UISyncManager> {
            self.0.clone()
        }
    }

    #[test]
    fn what_follows_the_snapshot_is_read_from_the_right_place() {
        let menu = |has_manager: bool| {
            let value = SyncValue::new("n", 0);
            let manager = UISyncManager::new();
            manager.register_sync_value(&value);
            (Menu(has_manager.then_some(manager)), value)
        };
        for (writes, reads) in [(true, true), (true, false), (false, true), (false, false)] {
            let ((server, sent), (client, received)) = (menu(writes), menu(reads));
            sent.set(5);
            let mut writer = Writer::new();
            server.write_initial_data(&mut writer);
            writer.write_str("next");
            let mut reader = Reader::new(writer.as_bytes());
            assert_eq!(client.read_initial_data(&mut reader), []);
            assert_eq!(reader.read_str(), "next", "{writes} {reads}");
            assert!(!reader.has_failed() && reader.remaining() == 0);
            assert_eq!(received.get(), if writes && reads { 5 } else { 0 });
        }
    }
}
