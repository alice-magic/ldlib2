//! `UIXmlProject` and `UIXmlProjectType` — an XML file as a project.
//!
//! Most projects are an object with a file around it. This one is its file: what is saved is the text, as it was
//! written, and not JSON with a text in it. So [`XmlProjectType`] has reading and writing of its own.
//!
//! Whoever shows the project reads the text with [`xml_of`], and writes it with [`set_xml`].
//!
//! # Deviations
//!
//! - A file that is not UTF-8 is not read. Java reads it, with question marks, and writes those back.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use serde_json::{Value, json};

use crate::editor::project::{Project, ProjectType};
use crate::gui::ui::elements::skin::icon;
use crate::gui::ui::style::values::Texture;
use crate::utils::assets::AssetFiles;
use crate::utils::data::CompoundTag;

/// What the type is called, a translation key.
pub const NAME: &str = "project.xml";

/// What is in a new one.
const NEW: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<ldlib2-ui xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
           xsi:noNamespaceSchemaLocation="https://raw.githubusercontent.com/Low-Drag-MC/LDLib2/refs/heads/1.21/ldlib2-ui.xsd">
    <stylesheet location="ldlib2:lss/mc.lss"/>
    <style>
        .flex-1 {
            flex: 1;
        }
    </style>
    <root class="panel_bg" style="width: 150; height: 300">
        <button text="click me!"/>
    </root>
</ldlib2-ui>
"#;

/// `UIXmlProject`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct XmlProject {
    xml: String,
}

impl Project for XmlProject {
    fn save(&self) -> CompoundTag {
        [("xml".to_owned(), json!(self.xml))].into_iter().collect()
    }

    fn load(&mut self, saved: &CompoundTag) {
        let xml = saved.get("xml").and_then(Value::as_str);
        self.xml = xml.unwrap_or_default().to_owned();
    }

    fn init_new(&mut self) {
        self.xml = NEW.to_owned();
    }
}

/// `getXml` of a project of this type. Empty for one of another.
pub fn xml_of(project: &dyn Project) -> String {
    let saved = project.save();
    let xml = saved.get("xml").and_then(Value::as_str);
    xml.unwrap_or_default().to_owned()
}

/// `setXml`.
pub fn set_xml(project: &mut dyn Project, xml: &str) {
    let xml = XmlProject {
        xml: xml.to_owned(),
    };
    project.load(&xml.save());
}

/// `UIXmlProjectType.TYPE`.
#[derive(Clone, Copy, Debug, Default)]
pub struct XmlProjectType;

fn read(file: &Path, files: &AssetFiles) -> io::Result<String> {
    let found = files.locate(file).ok_or(ErrorKind::NotFound)?;
    fs::read_to_string(found)
}

impl ProjectType for XmlProjectType {
    fn name(&self) -> &str {
        NAME
    }

    fn suffix(&self) -> &str {
        ".xml"
    }

    fn create(&self) -> Box<dyn Project> {
        Box::new(XmlProject::default())
    }

    fn icon(&self) -> Texture {
        icon("xml")
    }

    fn load(&self, file: &Path, files: &AssetFiles) -> io::Result<Box<dyn Project>> {
        let xml = read(file, files)?;
        Ok(Box::new(XmlProject { xml }))
    }

    fn save(&self, project: &dyn Project, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(file, xml_of(project))
    }

    fn is_dirty(&self, project: &dyn Project, file: &Path, files: &AssetFiles) -> io::Result<bool> {
        Ok(xml_of(project) != read(file, files)?)
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::super::fixture::tools;
    use super::*;
    use crate::utils::assets::{AssetMounts, PackAssets};
    use crate::utils::scope::Scope;

    #[test]
    fn a_project_is_its_file_word_for_word() {
        let folder = std::env::temp_dir().join(format!("ldlib2-xml-{}", Uuid::new_v4()));
        let remove = folder.clone();
        let _scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        let files = AssetFiles {
            mounts: AssetMounts::new(&folder),
            packs: PackAssets::new([]),
        };
        let file = folder.join("ui").join("a.xml");
        let kind = XmlProjectType;
        assert!(kind.load(&file, &files).is_err());
        let mut project = kind.new_project();
        assert!(kind.is_dirty(&*project, &file, &files).is_err());

        let xml = "<ui>\r\n  <!-- as it was -->\n</ui>";
        set_xml(&mut *project, xml);
        kind.save(&*project, &file).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), xml);
        assert!(!kind.is_dirty(&*project, &file, &files).unwrap());
        let read = kind.load(&file, &files).unwrap();
        assert_eq!(xml_of(&*read), xml);
        fs::write(&file, "<ui/>").unwrap();
        assert!(kind.is_dirty(&*project, &file, &files).unwrap());
        fs::write(&file, [0xff, 0xfe]).unwrap();
        assert!(kind.load(&file, &files).is_err());
    }

    #[test]
    fn a_new_project_is_a_ui() {
        let (_client, tools) = tools();
        let project = XmlProjectType.new_project();
        let ui = tools.load_xml(&xml_of(&*project)).unwrap();
        assert!(ui.root.has_class("panel_bg"));
        let children = ui.root.children();
        assert_eq!(children.len(), 1);
        assert_eq!(&*children[0].element_name(), "button");
        assert_eq!(ui.stylesheets.len(), 1, "the other one is not there");
    }

    #[test]
    fn a_project_without_a_root_is_an_empty_ui() {
        let (_client, tools) = tools();
        for xml in [
            "<ldlib2-ui/>",
            "<ldlib2-ui><button/></ldlib2-ui>",
            "<root/>",
        ] {
            let ui = tools.load_xml(xml).unwrap();
            assert!(
                ui.root.children().is_empty() && ui.root.id().is_empty(),
                "{xml}"
            );
        }
        let mut project = XmlProject::default();
        assert_eq!(xml_of(&project), "");
        assert!(tools.load_xml("").is_none());
        project.load(&CompoundTag::new());
        assert_eq!(project, XmlProject::default());
        // The last of several is on top of the others.
        let two = "<ui><root id=\"a\" class=\"x\"/><root id=\"b\"/></ui>";
        let ui = tools.load_xml(two).unwrap();
        assert_eq!((&*ui.root.id(), ui.root.has_class("x")), ("b", true));
    }
}
