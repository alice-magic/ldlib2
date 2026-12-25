//! `test/ui/TestComponentExamples` and `TestElements`, with what `WikiComponentGalleryScenario`,
//! `WikiComponentSpecialScenario` and `ThemeGalleryScenario` do to them.
//!
//! Those take pictures for somebody to look at. What a program can say of the same screens is said here:
//! every component is there, has a size and is drawn, one at a time, and a theme reaches it.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use glam::Vec2;
use ldlib2::configurator::core::ConfigSearch;
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::color::ColorSelector;
use ldlib2::gui::ui::elements::container::{SplitView, TabView};
use ldlib2::gui::ui::elements::controls::{Toggle, ToggleGroup};
use ldlib2::gui::ui::elements::range::{ProgressBar, RangeBar};
use ldlib2::gui::ui::elements::scroll::ScrollerView;
use ldlib2::gui::ui::elements::selector::Selector;
use ldlib2::gui::ui::elements::slots::InventorySlots;
use ldlib2::gui::ui::elements::stacks::{FluidSlot, ItemSlot};
use ldlib2::gui::ui::elements::tag_editor::StructuredTagEditor;
use ldlib2::gui::ui::elements::text_field::TagField;
use ldlib2::gui::ui::elements::tree_list::{TreeList, ValueNode};
use ldlib2::gui::ui::style::engine::{StyleOrigin, Stylesheet};
use ldlib2::gui::ui::widget::{UI, UIElement, Widget};
use ldlib2::uitest::{Failure, TestContext};
use ldlib2::utils::search::ResultSink;
use serde_json::{Value, json};

use crate::{drawn, of, pass, value};

/// How long nothing is heard of a thread that is taken to hang. It is not waited for otherwise.
const HANG: Duration = Duration::from_secs(60);

/// `addExample`, in its order. What a file cannot say is in [`finish`].
const EXAMPLES: [(&str, &str); 21] = [
    (
        "button",
        r#"<button/><button text="disabled" active="false"/><button id="icon" text="pre icon"/>"#,
    ),
    (
        "label",
        r#"<label>1. Hello World!</label>
           <label style="horizontal-align: center">2. horizontal center</label>
           <label id="long" style="overflow: hidden">4. with overflow invisible! This is a super long text!</label>
           <label id="wrapped" style="text-wrap: wrap; adaptive-height: true">5. with wrap! This is a super long text! This is a super long text!</label>
           <label id="sized" style="font-size: 18; text-color: #3fff32">7. font, color and size!</label>"#,
    ),
    ("text-area", "<text-area/>"),
    (
        "progress-bar",
        r#"<progress-bar value="0.5"/><progress-bar id="third" value="0.3" text="Progress: 30%"/>"#,
    ),
    (
        "item-fluid-slots",
        r#"<item-slot/><item-slot id="apple"/><fluid-slot/><fluid-slot id="lava"/>"#,
    ),
    (
        "toggle",
        r#"<toggle text="my toggle" is-on="true"/>
           <toggle-group><toggle text="toggle 1"/><toggle id="second" text="toggle 2" is-on="true"/><toggle text="toggle 3"/></toggle-group>"#,
    ),
    (
        "switch",
        r#"<switch is-on="true"/><switch active="false"/>"#,
    ),
    (
        "selector",
        r#"<selector id="directions" default-value="north"><candidate>north</candidate><candidate>south</candidate></selector>"#,
    ),
    (
        "scroller",
        r#"<scroller-horizontal value="0.3"/><scroller-vertical value="0.6" style="height: 60"/>"#,
    ),
    (
        "text-field",
        r#"<text-field/><text-field value="editable" style="font-size: 13; height: 18"/>"#,
    ),
    ("tag-field", r#"<tag-field id="tag"/>"#),
    (
        "structured-tag-editor",
        r#"<structured-tag-editor style="width: 100%; height: 120"/>"#,
    ),
    ("tree-list", "<tree-list/>"),
    ("code-editor", "<code-editor/>"),
    ("scene", r#"<scene style="width: 100%; height: 100"/>"#),
    ("search-component", "<search-component/>"),
    ("color-selector", r#"<color-selector style="width: 40%"/>"#),
    (
        "tab-view",
        r#"<tab-view><tab text="Tab1"><tab-content style="height: 80"><label>Tab1 Content</label></tab-content></tab>
           <tab text="Tab2"><tab-content style="height: 80"><label>Tab2 Content</label></tab-content></tab></tab-view>"#,
    ),
    (
        "scroller-view",
        r#"<scroller-view style="width: 100%; height: 100"><button/><switch/><text-field/><button/><switch/><text-field/><button/><switch/><text-field/><button/></scroller-view>"#,
    ),
    (
        "graph-view",
        r#"<graph-view style="width: 100%; height: 100"><button style="position: absolute; left: 0; top: 0; transform: rotate(-45)"/><text-field style="position: absolute; width: 150; left: 30; top: 20"/></graph-view>"#,
    ),
    (
        "split-view",
        r#"<split-view-horizontal style="height: 100"><first><label>Left</label></first><second><label>right</label></second></split-view-horizontal>"#,
    ),
];

fn tree() -> ValueNode {
    let root = ValueNode::new(json!("root"));
    for (branch, leaves) in [("leaf 1", 0), ("branch 3", 1), ("branch 5", 2)] {
        let branch = root.create_child(json!(branch));
        for leaf in 0..leaves {
            branch.create_child(json!(format!("leaf {leaf}")));
        }
    }
    root
}

fn first<W: Widget>(root: &UIElement) -> Option<UIElement> {
    root.flatten()
        .into_iter()
        .find(|element| element.widget::<W>().is_some())
}

/// The search over the blocks. `is_done` is told of every word it is through with, on the thread it runs on.
fn block_search(is_done: impl Fn(&str) + Send + Sync + 'static) -> ConfigSearch {
    const BLOCKS: [&str; 3] = ["minecraft:stone", "minecraft:sandstone", "minecraft:dirt"];
    let search = move |word: &str, sink: &ResultSink<'_, Value>| {
        let wanted = word.to_lowercase();
        for block in BLOCKS.iter().filter(|block| block.contains(&wanted)) {
            sink.accept(json!(block));
        }
        is_done(word);
    };
    ConfigSearch {
        search: Arc::new(search),
        default: json!("minecraft:stone"),
        result_text: Rc::new(|block| block.as_str().unwrap_or_default().to_owned()),
    }
}

/// The part of an example that is an object and no attribute.
fn finish(name: &str, example: &UIElement) {
    let tag =
        json!({"name": "LDLib2", "count": 3, "ints": [10, 20, 30], "list": ["first", "second"]});
    match name {
        "item-fluid-slots" => {
            let (apple, lava) = (
                example.find("apple").unwrap(),
                example.find("lava").unwrap(),
            );
            let stack =
                serde_json::from_value(json!({"id": "minecraft:apple", "count": 1})).unwrap();
            of::<ItemSlot>(&apple).set_value(Some(stack), true);
            let fluid = ldlib2::gui::ui::elements::stacks::fluid_from_json(
                &json!({"id": "minecraft:lava", "amount": 1000}),
            );
            of::<FluidSlot>(&lava).set_value(fluid, true);
        }
        "tag-field" => of::<TagField>(&example.find("tag").unwrap()).set_value(tag, true),
        "structured-tag-editor" => {
            let editor = first::<StructuredTagEditor>(example).unwrap();
            of::<StructuredTagEditor>(&editor).set_value(tag, false);
        }
        "tree-list" => {
            let (list, root) = (first::<TreeList<ValueNode>>(example).unwrap(), tree());
            let list = of::<TreeList<ValueNode>>(&list);
            list.set_root(Some(root.clone()));
            list.expand_if(&root, &|_| true);
        }
        "search-component" => {
            let component = first::<Selector>(example).unwrap();
            of::<Selector>(&component).set_search(block_search(|_| {}));
        }
        _ => {}
    }
}

/// `createUI` — a list of toggles, of which one is on, and the example it is for beside it.
fn examples(t: &TestContext, sheets: Vec<Stylesheet>) -> UI {
    let ui = t.stage.load(
        r#"<ui><root style="width: 420; height: 230; flex-direction: row">
            <scroller-view id="example-list" style="width: 120; height: 100%"/>
            <element id="right" style="flex: 1; height: 100%; padding-all: 6; gap-all: 2; overflow: hidden"/>
        </root></ui>"#,
    );
    let root = ui.unwrap().root;
    let (list, right) = (
        root.find("example-list").unwrap(),
        root.find("right").unwrap(),
    );
    let group = ToggleGroup::default();
    for (name, xml) in EXAMPLES {
        let toggle = t.stage.elements.create("toggle").unwrap();
        toggle.set_id(&format!("example-{name}"));
        let example = t.stage.load(&format!(
            r#"<ui><root id="{name}" style="gap-all: 2">{xml}</root></ui>"#
        ));
        let example = example.unwrap().root;
        finish(name, &example);
        let right = right.downgrade();
        let own = of::<Toggle>(&toggle);
        own.set_text(name).set_group(Some(&group));
        let _shown = own.on_change(move |is_on| {
            if let Some(right) = right.upgrade().filter(|_| *is_on) {
                right.clear_children();
                right.add_child(&example);
            }
        });
        of::<ScrollerView>(&list).container.add_child(&toggle);
    }
    UI::new(root, sheets)
}

/// Turns on the toggle of an example, the way the scenarios do.
fn show(t: &mut TestContext, name: &str) -> Result<UIElement, Failure> {
    of::<Toggle>(&t.el(&format!("#example-{name}"))?).set_value(true, true);
    t.frames(2)?;
    t.el(&format!("#{name}"))
}

/// `TestComponentExamples` as `WikiComponentGalleryScenario` goes through it.
#[test]
fn every_component_is_shown_by_its_toggle() {
    pass("wiki_component_gallery", |t| {
        t.open("component_examples", examples(t, Vec::new()))?;
        for (name, xml) in EXAMPLES {
            let example = show(t, name)?;
            let right = t.el("#right")?;
            t.check(
                &format!("{name} is all there is"),
                right.children() == [example.clone()],
            );
            let on = t
                .query("#example-list toggle")?
                .filter("on", |toggle| value::<Toggle>(toggle))
                .list();
            t.check_equals(
                "one toggle is on",
                vec![format!("example-{name}")],
                on.iter().map(|own| own.id().to_string()).collect(),
            );
            let element = xml
                .trim_start_matches('<')
                .split([' ', '/', '>'])
                .next()
                .unwrap();
            let shown = drawn(t)?;
            let first = example.children()[0].clone();
            t.check_equals(name, element.to_owned(), first.element_name().to_string());
            t.check(
                &format!("{name} has a size"),
                first.size().min_element() > 0.0,
            );
            t.check(&format!("{name} is drawn"), shown.contains(&first));
        }
        Ok(())
    });
}

/// What the pictures of single examples are of.
#[test]
fn the_examples_show_what_they_are_about() {
    pass("component_examples", |t| {
        t.open("component_examples", examples(t, Vec::new()))?;

        let label = show(t, "label")?;
        let height = |id: &str| label.find(id).unwrap().size().y;
        t.check(
            "a wrapped text is higher than a line",
            height("wrapped") >= 2.0 * height("long"),
        );

        let bars = show(t, "progress-bar")?;
        t.check_equals(
            "30%",
            0.3,
            value::<ProgressBar>(&bars.find("third").unwrap()),
        );

        let slots = show(t, "item-fluid-slots")?;
        let apple = value::<ItemSlot>(&slots.find("apple").unwrap());
        t.check_equals(
            "an apple",
            Some("minecraft:apple".to_owned()),
            apple.map(|stack| stack.id.to_string()),
        );
        let lava = value::<FluidSlot>(&slots.find("lava").unwrap());
        t.check("a bucket of lava", lava.is_some());

        let toggles = show(t, "toggle")?;
        let group = toggles.children()[1].children();
        t.check_equals(
            "the second of three",
            vec![false, true, false],
            group.iter().map(value::<Toggle>).collect(),
        );
        let third = of::<Toggle>(&group[2]).button.clone();
        t.click(&third)?;
        t.check_equals(
            "and then the third",
            vec![false, false, true],
            group.iter().map(value::<Toggle>).collect(),
        );

        let scrollers = show(t, "scroller")?.children();
        t.check_equals(
            "both ways",
            vec![0.3, 0.6],
            scrollers.iter().map(value::<RangeBar>).collect(),
        );

        let list = first::<TreeList<ValueNode>>(&show(t, "tree-list")?).unwrap();
        t.check_equals(
            "every node is unfolded",
            7,
            of::<TreeList<ValueNode>>(&list).rows().len(),
        );

        let search = show(t, "search-component")?.children().remove(0);
        // It searches on a thread, of which the clock of the harness knows nothing: however many frames go by,
        // the machine may not have started it. So the thread says when it is through, and the frames wait.
        let (say, searched) = channel();
        of::<Selector>(&search).set_search(block_search(move |word| {
            let _ = say.send(word.to_owned());
        }));
        t.click(&search)?;
        t.type_text("stone")?;
        let is_through = || {
            searched
                .recv_timeout(HANG)
                .is_ok_and(|word| word == "stone")
        };
        t.require("it searches", (0..=5).any(|_| is_through()))?;
        t.wait_ticks(1)?;
        t.check_equals(
            "stones",
            json!(["minecraft:stone", "minecraft:sandstone"]),
            json!(&*of::<Selector>(&search).candidates()),
        );
        of::<Selector>(&search).hide();

        let colors = show(t, "color-selector")?.children().remove(0);
        t.check_equals(
            "a new one is blue",
            0xff43_abf0_u32 as i32,
            value::<ColorSelector>(&colors),
        );

        let tabs = show(t, "tab-view")?.children().remove(0);
        let view = of::<TabView>(&tabs);
        let second = view.tabs().remove(1);
        t.click(&second)?;
        t.check("the second page", view.selected() == Some(second.clone()));
        let pages = view
            .tabs()
            .into_iter()
            .filter_map(|tab| view.content_of(&tab));
        t.check_equals(
            "and no other",
            vec![false, true],
            pages.map(|page| page.is_displayed()).collect(),
        );

        let split = show(t, "split-view")?.children().remove(0);
        let view = of::<SplitView>(&split);
        let edge = view.first.position() + Vec2::new(view.first.size().x - 1.0, 50.0);
        t.drag(edge, edge + Vec2::new(split.size().x * 0.25, 0.0))?;
        t.check(
            "dragged from the half to three quarters",
            (view.percentage() - 75.0).abs() < 1.0,
        );
        Ok(())
    });
}

/// `ThemeGalleryScenario`. The rules of a theme are counted, for one with a typo in a selector loads as a
/// smaller one. Of the six themes, that share every selector, `dusk` is here as it is shipped.
#[test]
fn a_theme_reaches_every_component() {
    const MIN_RULES: usize = 40;
    const COMPONENTS: [&str; 10] = [
        "button",
        "toggle",
        "switch",
        "text-field",
        "selector",
        "progress-bar",
        "tab-view",
        "color-selector",
        "tree-list",
        "item-fluid-slots",
    ];
    pass("theme_gallery", |t| {
        let dusk = Stylesheet::parse(&t.stage.tools.properties, include_str!("dusk.lss"));
        t.check_equals("all of it is understood", Vec::new(), dusk.warnings());
        t.check("it loaded with its rules", dusk.rules().len() >= MIN_RULES);
        t.open("component_examples", examples(t, Vec::new()))?;
        for name in COMPONENTS {
            t.require_ui()?.styles().clear_stylesheets();
            let example = show(t, name)?;
            let component = example.children()[0].clone();
            let is_open = name == "selector";
            if is_open {
                of::<Selector>(&component).show();
                t.frames(2)?;
                t.check(
                    "its list is in the picture",
                    of::<Selector>(&component).dialog.size().y > 0.0,
                );
            }
            let themed = |component: &UIElement| {
                let parts = component.flatten().into_iter();
                let bags = parts.map(|part| part.style_bag().clone());
                let of_sheet = |bag: &ldlib2::gui::ui::style::engine::StyleBag| {
                    let ids = bag.registry().all().map(|(id, _)| id);
                    ids.filter_map(|id| bag.winner(id))
                        .filter(|slot| slot.origin == StyleOrigin::Stylesheet)
                        .count()
                };
                bags.map(|bag| of_sheet(&bag)).sum::<usize>()
            };
            t.check_equals("without the theme", 0, themed(&component));
            t.require_ui()?.styles().add_stylesheet(dusk.clone());
            t.frames(2)?;
            t.check(
                &format!("the theme says something about {name}"),
                themed(&component) > 0,
            );
            t.check(
                "and leaves it on the screen",
                component.size().min_element() > 0.0,
            );
            if is_open {
                of::<Selector>(&component).hide();
            }
        }
        Ok(())
    });
}

/// `WikiComponentSpecialScenario`, its `InventorySlots`: 36 slots, by the numbers the inventory has.
#[test]
fn the_inventory_has_thirty_six_slots() {
    pass("wiki_component_special: inventory", |t| {
        let ui = t
            .stage
            .load(r#"<ui><root><inventory-slots id="slots"/></root></ui>"#)?;
        t.open("inventory-slots", ui)?;
        let element = t.el("#slots")?;
        let slots = of::<InventorySlots>(&element);
        t.check_equals("in the hotbar", 9, slots.hotbar.children().len());
        t.check_equals(
            "in all",
            36,
            slots
                .rows
                .iter()
                .map(|row| row.children().len())
                .sum::<usize>()
                + 9,
        );
        for (index, slot) in [
            (0, &slots.hotbar.children()[0]),
            (31, &slots.rows[2].children()[4]),
        ] {
            t.check_equals(
                "its number",
                format!("inventory_{index}"),
                slot.id().to_string(),
            );
        }
        t.check(
            "the hotbar is below",
            slots.hotbar.position().y > slots.rows[2].position().y,
        );
        Ok(())
    });
}

/// `TestElements`, its third page — what is moved, stretched and turned is clicked where it is seen, inside
/// of something that is turned as well.
#[test]
fn a_transformed_button_is_clicked_where_it_is_seen() {
    pass("ui_elements: transform", |t| {
        let transforms = [
            "translate(10, 0)",
            "translate(0, -5)",
            "scale(1.5, 1)",
            "rotate(30)",
            "pivot(0, 0) rotate(30)",
        ];
        let button = |(index, transform): (usize, &&str)| {
            format!(r#"<button id="b{index}" style="width: 40; transform: {transform}"/>"#)
        };
        let buttons: String = transforms.iter().enumerate().map(button).collect();
        let inner: String = transforms
            .iter()
            .enumerate()
            .take(4)
            .map(|(index, transform)| button((index + 5, transform)))
            .collect();
        let ui = t.stage.load(&format!(
            r#"<ui><root style="width: 250; height: 300; gap-all: 30; padding-all: 40">{buttons}
                <element style="flex-direction: row; gap-all: 20; transform: translate(0, 10) rotate(15)">{inner}</element></root></ui>"#
        ))?;
        t.open("ui_elements", ui)?;
        for index in 0..9 {
            let id = format!("#b{index}");
            t.hover(&*id)?;
            t.check_hovered(&id);
        }
        let (moved, stretched) = (t.el("#b0")?, t.el("#b2")?);
        let seen = |element: &UIElement| ldlib2::uitest::target::bounds_of(element);
        t.check_equals("moved by 10", moved.position().x + 10.0, seen(&moved).min.x);
        t.check_equals("half as wide again", 60.0, seen(&stretched).size().x);
        t.check_equals(
            "around its middle",
            stretched.position().x - 10.0,
            seen(&stretched).min.x,
        );
        t.check_equals("and laid out as if nothing were", 40.0, stretched.size().x);
        Ok(())
    });
}
