//! `TextureValueTest` — what is drawn behind an element.
//!
//! Java asks a texture it built for its fields. A [`Texture`] here is what was asked for, and what draws it is
//! [`gui::texture`](ldlib2::gui::texture). So the class of the texture is its [`TextureShape`], and
//! `ResourceLocation.parse("minecraft:some_sprite")` is that text.
//!
//! Two of Java's tests are commented out there, about `file …` and `builtin …` without parentheses. That is a
//! syntax neither has any more, and `style::values` tests the one there is.

use ldlib2::gui::ui::style::values::{Texture, TextureShape};
use ldlib2::math::Rect;
use ldlib2::utils::ColorUtils;

#[track_caller]
fn parse(text: &str) -> Texture {
    Texture::parse(text).unwrap_or_else(|| panic!("{text} is malformed"))
}

/// `testComputeBlankOrEmpty`.
#[test]
fn nothing_and_empty_draw_nothing() {
    for text in ["", "  ", "empty"] {
        assert_eq!(parse(text).shape, TextureShape::Empty, "{text:?}");
    }
}

/// `testComputeBorderTexture`.
#[test]
fn a_border_has_a_width_and_a_color() {
    let border = parse("border(5, #FF00FF)");
    assert_eq!(border.shape, TextureShape::Border(5));
    assert_eq!(border.color, ColorUtils::parse_color("#FF00FF"));
    assert_eq!(border.color, Some(0xffff_00ff_u32 as i32));
}

/// `testComputeSpriteTexture` and `testComputeAdvancedSpriteTexture`.
#[test]
fn a_sprite_is_an_image_or_a_part_of_one() {
    let plain = TextureShape::Sprite {
        location: "minecraft:some_sprite".to_owned(),
        region: None,
        border: [0; 4],
    };
    assert_eq!(parse("sprite(some_sprite)").shape, plain);

    let sprite = parse("sprite(sprite_path, 0, 1, 2, 3, 4, 5, 6, 7, #FFFFFF)");
    let part = TextureShape::Sprite {
        location: "minecraft:sprite_path".to_owned(),
        region: Some(Rect::of_relative(0, 1, 2, 3)),
        border: [4, 5, 6, 7],
    };
    assert_eq!((sprite.shape, sprite.color), (part, Some(-1)));
}

/// `testComputeColorRectTexture`.
#[test]
fn a_color_fills_it() {
    assert_eq!(parse("#FF0000"), Texture::fill(0xffff_0000_u32 as i32));
}

/// `testComputeInvalidTexture`.
#[test]
fn a_word_is_no_texture() {
    assert_eq!(Texture::parse("invalid_texture"), None);
}
