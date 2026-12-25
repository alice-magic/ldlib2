//! `test/StyleUserLayerTest`, `test/UIElementTreeTest`, and the demos `TestLSS`, `TestBuiltinStyles`,
//! `TestAnimation` and `TestDoc` — what a stylesheet, a class or an animation does to elements in a UI.
//!
//! `style::engine` tests the user layer as well, on elements made up for that. Here they are those of a
//! [`ModularUI`], which is what Java's tests are about: whether the tree tells the engine what it has to.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;
use ldlib2::gui::ui::elements::controls::{Button, Toggle, ToggleGroupElement};
use ldlib2::gui::ui::elements::range::ProgressBar;
use ldlib2::gui::ui::elements::scroll::ScrollerView;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::elements::text_area::TextArea;
use ldlib2::gui::ui::elements::text_field::{FieldMode, TextField};
use ldlib2::gui::ui::elements::{Bindable, bind_source};
use ldlib2::gui::ui::style::animation::StyleAnimation;
use ldlib2::gui::ui::style::engine::{StyleOrigin, Stylesheet, StylesheetManager};
use ldlib2::gui::ui::style::properties::PropertyRegistry as P;
use ldlib2::gui::ui::style::values::{StyleValue, Transform2D};
use ldlib2::gui::ui::widget::{EventKind, ModularUI, Plain, UI, UIElement, Widget};
use ldlib2::math::{Eases, Size};
use ldlib2::uitest::{Failure, Stage, TestContext};
use ldlib2::utils::animation::Animation;

use crate::{of, pass, ui_of, value};

const THEME: &str = "minecraft:alt";
const USER: &str = "minecraft:uniform";
const INLINE: &str = "minecraft:illageralt";

fn stage() -> Stage {
    Stage::new(())
}

fn plain(stage: &Stage) -> UIElement {
    stage.tools.element(Plain)
}

fn with_class(stage: &Stage, class: &str) -> UIElement {
    let element = plain(stage);
    element.add_class(class);
    element
}

/// `setMenu(null)`, by which an element without a screen gets its UI.
fn attach(root: &UIElement) -> ModularUI {
    let ui = ModularUI::new(ui_of(root), Instant::now());
    ui.init(Size::of(400, 300));
    ui
}

fn theme_sheet(stage: &Stage, selector: &str) -> Stylesheet {
    Stylesheet::parse(
        &stage.tools.properties,
        &format!("{selector} {{ font: {THEME}; }}"),
    )
}

fn user_sheet(stage: &Stage, selector: &str) -> Stylesheet {
    let text = format!("{selector} {{ font: {USER}; }}");
    let rules = Stylesheet::parse(&stage.tools.properties, &text).rules();
    Stylesheet::new(rules, StyleOrigin::User).unwrap()
}

#[track_caller]
fn expect_font(ui: &ModularUI, element: &UIElement, expected: Option<&str>, when: &str) {
    ui.styles().calculate_style();
    let expected = expected.map(|font| StyleValue::Identifier(font.to_owned()));
    assert_eq!(element.style_bag().computed(P::FONT), expected, "{when}");
}

/// `StyleUserLayerTest.userSheetBeatsAnyThemeRuleButNotInline`.
#[test]
fn a_user_sheet_beats_any_theme_rule_but_not_inline() {
    let stage = stage();
    let themed = with_class(&stage, "x");
    themed.set_id("themed");
    let inline = plain(&stage);
    assert!(inline.style().at(StyleOrigin::Inline).lss("font", INLINE));
    let root = plain(&stage);
    root.add_child(&themed);
    root.add_child(&inline);
    let ui = attach(&root);
    let engine = ui.styles();
    engine.add_stylesheet(theme_sheet(&stage, "#themed.x:not(a):not(b)"));
    let user = user_sheet(&stage, "*");
    engine.add_stylesheet(user.clone());

    expect_font(&ui, &themed, Some(USER), "a more specific theme rule");
    expect_font(&ui, &inline, Some(INLINE), "an inline value");
    expect_font(&ui, &root, Some(USER), "an element no theme rule matches");
    assert!(engine.remove_stylesheet(&user));
    expect_font(&ui, &themed, Some(THEME), "after the user sheet came off");
    expect_font(&ui, &root, None, "after it came off, unstyled");
}

/// `StyleUserLayerTest.userRulesFollowClassChanges`.
#[test]
fn user_rules_follow_class_changes() {
    let stage = stage();
    let (root, element) = (plain(&stage), with_class(&stage, "x"));
    root.add_child(&element);
    let ui = attach(&root);
    ui.styles()
        .add_stylesheet(theme_sheet(&stage, ".x:not(a):not(b)"));
    ui.styles().add_stylesheet(user_sheet(&stage, ".pref"));

    expect_font(&ui, &element, Some(THEME), "before it matches the rule");
    element.add_class("pref");
    expect_font(&ui, &element, Some(USER), "once it matches the rule");
    element.remove_class("pref");
    expect_font(&ui, &element, Some(THEME), "once it no longer does");
}

/// `StyleUserLayerTest.localUserSheetStaysInItsSubtree`.
#[test]
fn a_local_user_sheet_stays_in_its_subtree() {
    let stage = stage();
    let (root, owner) = (plain(&stage), plain(&stage));
    let [inside, outside, added] = [(); 3].map(|()| with_class(&stage, "x"));
    owner.add_child(&inside);
    root.add_child(&owner);
    root.add_child(&outside);
    let ui = attach(&root);
    ui.styles()
        .add_stylesheet(theme_sheet(&stage, ".x:not(a):not(b)"));
    let user = user_sheet(&stage, "*");
    owner.add_local_stylesheet(user.clone());

    expect_font(&ui, &inside, Some(USER), "inside the owner");
    expect_font(&ui, &outside, Some(THEME), "outside the owner");
    owner.add_child(&added);
    expect_font(&ui, &added, Some(USER), "a child added later");
    assert!(owner.remove_local_stylesheet(&user));
    expect_font(&ui, &inside, Some(THEME), "after the sheet came off");
    expect_font(&ui, &added, Some(THEME), "after it came off, a later child");
}

/// `StyleUserLayerTest.sheetsOnlyApplyAtStylesheetOrUser`.
#[test]
fn sheets_only_apply_at_stylesheet_or_user() {
    use StyleOrigin::{Animation, Default, Important, Inline};
    for origin in [Default, Inline, Animation, Important] {
        assert!(Stylesheet::new(Vec::new(), origin).is_none(), "{origin:?}");
    }
    let parsed = theme_sheet(&stage(), "a");
    assert_eq!(parsed.origin(), StyleOrigin::Stylesheet);
}

/// `UIElementTreeTest.idChangedAfterAttachIsLookedUpByTheNewId`. An id that is cleared is empty here.
#[test]
fn an_id_changed_after_attaching_is_looked_up_by_the_new_one() {
    let stage = stage();
    let (root, child) = (plain(&stage), plain(&stage));
    child.set_id("before");
    root.add_child(&child);
    let ui = attach(&root);
    assert!(ui.find("before") == Some(child.clone()));
    child.set_id("after");
    assert!(ui.find("before").is_none());
    assert!(ui.find("after") == Some(child.clone()));
    child.set_id("");
    assert!(ui.find("after").is_none());
    child.set_id("again");
    root.remove_child(&child);
    assert!(ui.find("again").is_none());
}

/// `UIElementTreeTest.reorderChildrenKeepsChildrenAttached`. A refused order is false and not thrown.
#[test]
fn reordering_children_keeps_them_attached() {
    let stage = stage();
    let root = plain(&stage);
    let [a, b, c] = ["a", "b", "c"].map(|id| {
        let child = plain(&stage);
        child.set_id(id);
        root.add_child(&child);
        child
    });
    let ui = attach(&root);
    let removals = Rc::new(Cell::new(0));
    let heard = Rc::clone(&removals);
    let _heard = a.on(EventKind::Removed, move |_| heard.set(heard.get() + 1));
    let order = [c.clone(), a.clone(), b.clone()];
    assert!(root.reorder_children(&order));
    assert!(root.children() == order);
    assert!(a.parent() == Some(root.clone()) && a.ui() == Some(ui.clone()));
    assert!(ui.find("a") == Some(a.clone()));
    assert_eq!(removals.get(), 0);
    assert!(
        !root.reorder_children(&[a.clone(), b.clone()]),
        "one missing"
    );
    assert!(!root.reorder_children(&[a.clone(), a, b]), "one twice");
    assert!(root.children() == order, "a refused order changes nothing");
}

/// `UIElementTreeTest.contentHostIsWhereChildrenGo`.
#[test]
fn the_content_host_is_where_children_go() {
    let stage = stage();
    let element = plain(&stage);
    assert!(element.as_widget().content_host(&element) == element);
    let scroller = stage.elements.create("scroller-view").unwrap();
    let view = of::<ScrollerView>(&scroller);
    assert!(view.content_host(&scroller) == view.container);
}

/// `TestLSS` — a stylesheet is typed into an editor, and what it says is seen at once.
#[test]
fn a_stylesheet_is_edited_while_it_applies() {
    pass("lss", |t| {
        let ui = t.stage.load(
            r##"<ui><root style="width: 300; height: 150; flex-direction: row">
                <element style="flex: 2; height: 100%; overflow: hidden">
                    <code-editor id="editor" style="width: 100%; height: 100%"/>
                </element>
                <element style="flex: 1; height: 100%; overflow: hidden">
                    <element id="target"/>
                </element>
            </root></ui>"##,
        )?;
        let properties = Rc::clone(&t.stage.tools.properties);
        let initial = "#target {\n  width: 50;\n  height: 50;\n  background: #fff;\n}";
        let sheet = Stylesheet::parse(&properties, initial);
        let editor = ui.root.find("editor").unwrap();
        let area = of::<TextArea>(&editor);
        area.set_value(initial.lines().map(str::to_owned).collect(), false);
        let (target, current) = (ui.root.find("target").unwrap(), Cell::new(sheet.clone()));
        let _edits = area.on_change(move |lines| {
            let next = Stylesheet::parse(&properties, &lines.join("\n"));
            let Some(ui) = target.ui() else { return };
            ui.styles()
                .remove_stylesheet(&current.replace(next.clone()));
            ui.styles().add_stylesheet(next);
        });
        t.open("lss", UI::new(ui.root, vec![sheet]))?;
        t.check_bounds("#target", |area| area.size() == Vec2::splat(50.0));
        t.type_into("#editor", "#target { width: 80; height: 20 }")?;
        t.check_bounds("#target", |area| area.size() == Vec2::new(80.0, 20.0));
        t.type_into("#editor", "#target { width: ")?;
        t.check_bounds("#target", |area| area.size().y == 0.0);
        let sheets = t.require_ui()?.styles().stylesheets().len();
        t.check_equals("sheets left behind", 1, sheets);
        Ok(())
    });
}

fn switch_theme(toggle: &UIElement, sheet: Stylesheet) {
    let own = toggle.downgrade();
    let _switch = of::<Toggle>(toggle).on_change(move |is_on| {
        let ui = own.upgrade().and_then(|own| own.ui());
        if let Some(ui) = ui.filter(|_| *is_on) {
            ui.styles().clear_stylesheets();
            ui.styles().add_stylesheet(sheet.clone());
        }
    });
}

/// `TestBuiltinStyles` — one toggle for each theme, of which one is on, and its sheet the only one. The
/// themes are resources, which this crate has none of, so these stand in for them.
#[test]
fn the_themes_take_turns() {
    pass("builtin_styles", |t| {
        let root = t.stage.tools.element(Plain);
        root.add_class("panel_bg").layout().width(200.0);
        let group = t.stage.tools.element(ToggleGroupElement::default());
        root.add_child(&group);
        for (index, theme) in StylesheetManager::THEMES.into_iter().enumerate() {
            let lss = format!(".panel_bg {{ padding-all: {}; }}", index + 1);
            let sheet = Stylesheet::parse(&t.stage.tools.properties, &lss);
            let location = StylesheetManager::theme(theme);
            t.stage
                .sheets
                .register_builtin(format!("{location}.lss"), sheet);
            let toggle = t.stage.tools.element(Toggle::new(&t.stage.tools));
            of::<Toggle>(&toggle).set_text(theme);
            toggle.set_id(theme);
            group.add_child(&toggle);
            switch_theme(&toggle, t.stage.sheets.get(&location).unwrap());
        }
        let first = t
            .stage
            .sheets
            .get(&StylesheetManager::theme("gdp"))
            .unwrap();
        of::<Toggle>(&root.find("gdp").unwrap()).set_value(true, false);
        t.open("builtin_styles", UI::new(root.clone(), vec![first]))?;
        for (index, theme) in StylesheetManager::THEMES.into_iter().enumerate().skip(1) {
            t.click(&*format!("#{theme} .__toggle_button__"))?;
            let is_on = |element: &UIElement| value::<Toggle>(element);
            let on: Vec<_> = group
                .children()
                .iter()
                .filter(|own| is_on(own))
                .map(UIElement::id)
                .collect();
            t.check_equals(
                "the toggle that is on",
                vec![theme.to_owned()],
                on.iter().map(ToString::to_string).collect(),
            );
            let inset = group.position() - root.position();
            t.check_equals(
                "the padding of the theme",
                Vec2::splat(index as f32 + 1.0),
                inset,
            );
        }
        Ok(())
    });
}

/// How `#target` is moved and faded now.
fn look(t: &TestContext) -> Result<(Transform2D, f32), Failure> {
    let style = t.el("#target")?.style();
    Ok((style.transform(), style.opacity()))
}

fn animation(duration: f32, delay: f32, ease: Eases) -> StyleAnimation {
    StyleAnimation::new(Animation {
        duration,
        delay,
        ease,
    })
}

/// `TestAnimation` — there and back, a stop on the way, and a layout that is animated.
#[test]
fn an_element_is_animated_there_and_back() {
    pass("animation", |t| {
        let ui = t.stage.load(
            r#"<ui><root style="width: 300; height: 300; padding-all: 10">
                <element style="flex: 1"/>
                <element id="target" style="width: 100; height: 100"/>
                <button id="there"/><button id="optional"/><button id="resize"/>
            </root></ui>"#,
        )?;
        let on_click = |id: &str, run: fn(&UIElement, &ModularUI)| {
            let target = ui.root.find("target").unwrap();
            let button = ui.root.find(id).unwrap();
            of::<Button>(&button).on_click(move |_| run(&target, &target.ui().unwrap()));
        };
        let away = Transform2D {
            scale: Vec2::splat(0.5),
            ..Transform2D::parse("translate(100, 0)").unwrap()
        };
        on_click("there", |target, ui| {
            let away = Transform2D {
                scale: Vec2::splat(0.5),
                ..Transform2D::parse("translate(100, 0)").unwrap()
            };
            let own = target.downgrade();
            let _run = animation(1.0, 0.0, Eases::QUAD_IN_OUT)
                .target(target.style_bag())
                .to(P::TRANSFORM_2D, StyleValue::Transform(away))
                .to(P::OPACITY, 0.0_f32)
                .on_finished(move |bag| {
                    let Some(ui) = own.upgrade().and_then(|own| own.ui()) else {
                        return;
                    };
                    let _back = animation(1.0, 0.0, Eases::QUART_IN_OUT)
                        .target(bag)
                        .to(
                            P::TRANSFORM_2D,
                            StyleValue::Transform(Transform2D::IDENTITY),
                        )
                        .to(P::OPACITY, 1.0_f32)
                        .start(ui.animations());
                })
                .start(ui.animations());
        });
        on_click("optional", |target, ui| {
            let _run = animation(2.0, 0.0, Eases::QUAD_IN_OUT)
                .target(target.style_bag())
                .frames(P::OPACITY, [(0.5, StyleValue::Float(0.0))])
                .start(ui.animations());
        });
        on_click("resize", |target, ui| {
            let own = target.downgrade();
            let properties = Rc::clone(target.style_bag().registry());
            let _run = animation(1.0, 0.0, Eases::QUART_IN_OUT)
                .target(target.style_bag())
                .lss(&properties, "width", "250")
                .lss(&properties, "height", "150")
                .on_finished(move |bag| {
                    let Some(ui) = own.upgrade().and_then(|own| own.ui()) else {
                        return;
                    };
                    let _back = animation(1.0, 1.0, Eases::QUART_IN_OUT)
                        .target(bag)
                        .lss(bag.registry(), "width", "100")
                        .lss(bag.registry(), "height", "100")
                        .start(ui.animations());
                })
                .start(ui.animations());
        });
        t.options.settle_ms = 0;
        t.open("animation", ui)?;

        let start = t.elapsed();
        t.click("#there")?;
        let mut furthest = (Transform2D::IDENTITY, 1.0);
        while t.elapsed().saturating_sub(start).as_millis() < 1_400 {
            t.frame()?;
            let now = look(t)?;
            if now.1 < furthest.1 {
                furthest = now;
            }
        }
        t.check("it all but vanished", furthest.1 < 0.01);
        t.check(
            "where it was sent",
            (furthest.0.scale - away.scale).length() < 0.02,
        );
        t.wait_ms(1_000)?;
        t.check_equals("it is back", (Transform2D::IDENTITY, 1.0), look(t)?);

        t.click("#optional")?;
        t.wait_ms(1_000)?;
        let half_way = look(t)?.1;
        t.check("half way it is gone", half_way < 0.1);
        t.wait_ms(1_300)?;
        t.check_equals("at the end it is as it was", 1.0, look(t)?.1);

        t.click("#resize")?;
        t.wait_ms(1_300)?;
        t.check_bounds("#target", |area| area.size() == Vec2::new(250.0, 150.0));
        t.wait_ms(2_000)?;
        t.check_bounds("#target", |area| area.size() == Vec2::splat(100.0));
        Ok(())
    });
}

/// `TestDoc.step4` and `step5` — a button turns a picture, and one that is made of listeners alone does
/// the same and lights up under the pointer.
#[test]
fn a_button_can_be_made_of_listeners() {
    pass("doc: interaction", |t| {
        let ui = t.stage.load(
            r#"<ui><root style="padding-all: 7; gap-all: 5">
                <element id="image" style="width: 80; height: 80"/>
                <element style="flex-direction: row">
                    <element id="less" style="padding-horizontal: 3"><label style="adaptive-width: true">-45°</label></element>
                    <element style="flex: 1"/>
                    <button id="more" text="+45°"/>
                </element>
            </root></ui>"#,
        )?;
        let turn = |by: f32| {
            let image = ui.root.find("image").unwrap();
            move || {
                let transform = image.style().transform();
                image.style().set_transform(Transform2D {
                    rotation: transform.rotation + by,
                    ..transform
                });
            }
        };
        let (less, more) = (turn(-45.0), turn(45.0));
        of::<Button>(&ui.root.find("more").unwrap()).on_click(move |_| more());
        let element = ui.root.find("less").unwrap();
        let _down = element.on(EventKind::MouseDown, move |_| less());
        let _enter = element.on_capture(EventKind::MouseEnter, |event| {
            event.current.add_class("lit");
        });
        let _leave = element.on_capture(EventKind::MouseLeave, |event| {
            event.current.remove_class("lit");
        });
        t.open("doc", ui)?;
        let rotation =
            |t: &TestContext| Ok::<_, Failure>(t.el("#image")?.style().transform().rotation);
        t.click("#more")?;
        t.click("#more")?;
        t.check_equals("twice to the right", 90.0, rotation(t)?);
        t.check("not lit yet", !t.el("#less")?.has_class("lit"));
        t.click("#less")?;
        t.check_equals("and once to the left", 45.0, rotation(t)?);
        t.check_class("#less", "lit");
        t.hover("#more")?;
        t.check("not lit any more", !t.el("#less")?.has_class("lit"));
        Ok(())
    });
}

/// `TestDoc.step6` and `step6_2` — the same look, once set on each element and once from a stylesheet,
/// comments and all.
#[test]
fn a_stylesheet_says_what_code_does() {
    let stage = stage();
    let sheet = r#"
        // id selector
        #root {
            background: built-in(ui-gdp:BORDER);
            padding-all: 7;
            gap-all: 5;
        }
        // class selector
        .image {
            width: 80;
            height: 80;
            background: sprite(ldlib2:textures/gui/icon.png);
        }
        // element selector
        #root label {
            horizontal-align: center;
        }"#;
    let sheet = Stylesheet::parse(&stage.tools.properties, sheet);
    assert_eq!(sheet.warnings(), []);
    let build = |is_inline: bool| {
        let root = stage.load(
            r#"<ui><root id="root"><label>LSS example</label><button text="Click Me!"/><element class="image"/></root></ui>"#,
        );
        let root = root.unwrap().root;
        if is_inline {
            let [label, _, image] = <[UIElement; 3]>::try_from(root.children()).ok().unwrap();
            for (element, name, raw) in [
                (&label, "horizontal-align", "center"),
                (&image, "width", "80"),
                (&image, "height", "80"),
                (&image, "background", "sprite(ldlib2:textures/gui/icon.png)"),
                (&root, "background", "built-in(ui-gdp:BORDER)"),
                (&root, "padding-all", "7"),
                (&root, "gap-all", "5"),
            ] {
                assert!(element.style().lss(name, raw), "{name}: {raw}");
            }
        }
        let sheets = if is_inline {
            Vec::new()
        } else {
            vec![sheet.clone()]
        };
        let ui = ModularUI::new(UI::new(root, sheets), Instant::now());
        ui.init(Size::of(400, 300));
        ui
    };
    let (coded, styled) = (build(true), build(false));
    for (a, b) in coded.elements().iter().zip(styled.elements()) {
        assert_eq!(a.rect(), b.rect(), "{}", a.element_name());
        for (id, property) in stage.tools.properties.all() {
            let (a, b) = (a.style_bag().computed(id), b.style_bag().computed(id));
            assert_eq!(a, b, "{}", property.name());
        }
    }
    let image = &styled.select(".image")[0];
    assert_eq!(image.size(), Vec2::splat(80.0));
    assert_eq!(styled.elements().len(), coded.elements().len());
}

/// `TestDoc.step7` — a number that two buttons, a field, a label and a bar share.
#[test]
fn several_widgets_show_one_value() {
    pass("doc: data bindings", |t| {
        let ui = t.stage.load(
            r#"<ui><root style="width: 100; padding-all: 7; gap-all: 5">
                <element style="flex-direction: row">
                    <button id="less" text="-"/>
                    <text-field id="field" style="flex: 1"/>
                    <button id="more" text="+"/>
                </element>
                <label id="label"/>
                <progress-bar id="bar"/>
            </root></ui>"#,
        )?;
        let holder = Rc::new(Cell::new(0_i32));
        let find = |id: &str| ui.root.find(id).unwrap();
        for (id, by) in [("less", -1), ("more", 1)] {
            let holder = Rc::clone(&holder);
            of::<Button>(&find(id))
                .on_click(move |_| holder.set((holder.get() + by).clamp(0, 100)));
        }
        let (field, label, bar) = (find("field"), find("label"), find("bar"));
        of::<TextField>(&field).set_mode(FieldMode::number(
            ldlib2::configurator::core::NumberType::Integer,
            0.0,
            100.0,
        ));
        let typed = Rc::clone(&holder);
        let _typed =
            of::<TextField>(&field).on_change(move |text| typed.set(text.parse().unwrap()));
        let shown = Rc::clone(&holder);
        let _a = bind_source::<TextField>(&field, move || shown.get().to_string()).unwrap();
        let shown = Rc::clone(&holder);
        let _b = bind_source::<TextElement>(&label, move || {
            Text::literal(format!("Binding: {}", shown.get()))
        })
        .unwrap();
        let shown = Rc::clone(&holder);
        let _c = bind_source::<ProgressBar>(&bar, move || shown.get() as f32 / 100.0).unwrap();
        t.open("doc", ui)?;

        t.check_value("#field", "0");
        t.click("#less")?;
        t.check_equals("no less than 0", 0, holder.get());
        for _ in 0..3 {
            t.click("#more")?;
        }
        t.check_value("#field", "3");
        t.check_text("#label", "Binding: 3");
        t.check_value("#bar", 0.03_f32);
        t.type_into("#field", "72")?;
        t.check_equals("what was typed", 72, holder.get());
        t.check_text("#label", "Binding: 72");
        t.type_into("#field", "720")?;
        t.check("no more than 100", holder.get() <= 100);
        t.type_into("#field", "100")?;
        t.click("#more")?;
        t.check_equals("nor by a button", 100, holder.get());
        Ok(())
    });
}
