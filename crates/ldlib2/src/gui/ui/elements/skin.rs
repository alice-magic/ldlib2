//! What the elements look like by themselves: the entries of `Sprites`, `Icons` and `ColorPattern` that
//! their constructors use.
//!
//! They are LSS text and not values, for that is the one form a [`Texture`] has that is a constant. The
//! rest of the three classes is for other packages to bring.

use super::super::style::values::Texture;
use crate::gui::texture::Icons;

macro_rules! sprites {
    ($sheet:literal: $($name:ident = $region:literal;)*) => {
        $(
            #[doc = concat!("The sprite at `", $region, "`: `x, y, width, height`, and its border.")]
            pub(crate) const $name: &str = concat!("sprite(", $sheet, ", ", $region, ")");
        )*
    };
}

// `Sprites`.
sprites! { "ldlib2:textures/gui/gdp_styles.png":
    RECT_RD = "1, 29, 13, 13, 4, 4, 4, 4";
    RECT_RD_LIGHT = "1, 15, 13, 13, 4, 4, 4, 4";
    RECT_RD_DARK = "1, 43, 13, 13, 4, 4, 4, 4";
    RECT_RD_SOLID = "1, 1, 13, 13, 2, 2, 2, 2";
    RECT_RD_T = "15, 29, 13, 13, 4, 4, 4, 4";
    RECT_RD_T_SOLID = "15, 1, 13, 13, 4, 4, 4, 4";
    RECT_SOLID = "29, 1, 13, 13, 1, 1, 1, 1";
    RECT_DARK = "29, 43, 13, 13, 4, 4, 4, 4";
    BORDER = "86, 131, 16, 16, 5, 5, 5, 5";
    BORDER_RT1 = "120, 131, 16, 16, 5, 5, 5, 5";
    BORDER_THICK_RT1 = "205, 154, 16, 16, 6, 6, 6, 6";
    BORDER1_RT1 = "120, 205, 16, 16, 6, 6, 6, 6";
    BORDER1_THICK_RT1 = "205, 205, 16, 16, 6, 6, 6, 6";
    SCROLL_CONTAINER_V = "48, 198, 5, 7, 2, 2, 2, 2";
    SCROLL_BAR_V = "48, 174, 5, 7, 2, 2, 2, 2";
    SCROLL_BAR_LIGHT_V = "48, 182, 5, 7, 2, 2, 2, 2";
    SCROLL_BAR_WHITE_V = "48, 190, 5, 7, 2, 2, 2, 2";
    SCROLL_CONTAINER_H = "55, 200, 7, 5, 2, 2, 2, 2";
    SCROLL_BAR_H = "55, 182, 7, 5, 2, 2, 2, 2";
    SCROLL_BAR_LIGHT_H = "55, 188, 7, 5, 2, 2, 2, 2";
    SCROLL_BAR_WHITE_H = "55, 194, 7, 5, 2, 2, 2, 2";
    PROGRESS_CONTAINER = "237, 130, 18, 11, 4, 4, 4, 4";
    PROGRESS_BAR = "241, 164, 10, 3, 1, 1, 1, 1";
    TAB = "242, 85, 13, 13, 3, 3, 3, 3";
    TAB_DARK = "242, 71, 13, 13, 3, 3, 3, 3";
    TAB_WHITE = "242, 113, 13, 13, 3, 3, 3, 3";
}

// `Icons`. The arrows are `…_NO_BAR_S`, then the same in `LIGHT` and in `WHITE`.
sprites! { "ldlib2:textures/gui/icon/gdp_icons.png":
    CHECK_SPRITE = "72, 0, 12, 12";
    DOWN_ARROW = "36, 24, 12, 12";
    DOWN_S = "114, 230, 5, 5";
    DOWN_S_LIGHT = "126, 230, 5, 5";
    DOWN_S_WHITE = "132, 230, 5, 5";
    UP_S = "114, 226, 5, 5";
    UP_S_LIGHT = "126, 226, 5, 5";
    UP_S_WHITE = "132, 226, 5, 5";
    LEFT_S = "154, 240, 5, 5";
    LEFT_S_LIGHT = "174, 240, 5, 5";
    LEFT_S_WHITE = "184, 240, 5, 5";
    RIGHT_S = "158, 240, 5, 5";
    RIGHT_S_LIGHT = "178, 240, 5, 5";
    RIGHT_S_WHITE = "188, 240, 5, 5";
}

/// `ItemSlot.ITEM_SLOT_TEXTURE` — `RECT_RD_T`, a little darker.
pub(crate) const ITEM_SLOT: &str = "sprite(ldlib2:textures/gui/gdp_styles.png, \
     15, 29, 13, 13, 4, 4, 4, 4) color(#ffbbbbbb)";

/// `Icons.EDIT_FILE`.
pub(crate) const EDIT_FILE: &str = "icon(edit_file)";

/// `ColorPattern.WHITE`.
pub(crate) const WHITE: &str = "#ffffffff";
/// `ColorPattern.GRAY`.
pub(crate) const GRAY: &str = "#ff666666";
/// `ColorPattern.LIGHT_GRAY`.
pub(crate) const LIGHT_GRAY: &str = "#ffaaaaaa";
/// `ColorPattern.T_GRAY`.
pub(crate) const T_GRAY: &str = "#66666666";
/// `ColorPattern.BLUE`.
pub(crate) const BLUE: &str = "#ff4852ff";
/// `ColorPattern.T_BLUE`.
pub(crate) const T_BLUE: &str = "#884852ff";
/// `ColorPattern.T_WHITE`.
pub(crate) const T_WHITE: &str = "#88ffffff";
/// `ColorPattern.T_BLACK`.
pub(crate) const T_BLACK: &str = "#44222222";
/// `new ColorRectTexture(0x80FFFFFF)`, which a slot has over it while it is hovered or dragged onto.
pub(crate) const HALF_WHITE: &str = "#80ffffff";
/// `ColorPattern.LIGHT_GRAY.color`, which a placeholder is written in.
pub(crate) const PLACEHOLDER_COLOR: i32 = 0xffaa_aaaa_u32 as i32;

/// One of `Icons`, by the name of the constant in lower case.
pub(crate) fn icon(name: &str) -> Texture {
    Icons::get(name).unwrap_or_default()
}

/// The texture one of these stands for. Nothing for text that is not one.
pub(crate) fn texture(lss: &str) -> Texture {
    Texture::parse(lss).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::super::style::values::TextureShape;
    use super::*;

    #[test]
    fn every_entry_is_a_texture() {
        for lss in [
            RECT_RD,
            RECT_RD_SOLID,
            RECT_SOLID,
            BORDER1_RT1,
            ITEM_SLOT,
            SCROLL_BAR_WHITE_H,
            PROGRESS_BAR,
            TAB_WHITE,
        ] {
            let shape = texture(lss).shape;
            assert!(
                matches!(shape, TextureShape::Sprite { border, .. } if border != [0; 4]),
                "{lss}"
            );
        }
        for lss in [CHECK_SPRITE, DOWN_ARROW, RIGHT_S_WHITE] {
            let shape = texture(lss).shape;
            assert!(
                matches!(
                    shape,
                    TextureShape::Sprite {
                        region: Some(_),
                        ..
                    }
                ),
                "{lss}"
            );
        }
        for lss in [
            WHITE, GRAY, LIGHT_GRAY, T_GRAY, BLUE, T_BLUE, T_WHITE, T_BLACK, HALF_WHITE,
        ] {
            assert_eq!(texture(lss).shape, TextureShape::Fill, "{lss}");
        }
        assert!(matches!(
            texture(EDIT_FILE).shape,
            TextureShape::Icon { .. }
        ));
        assert_eq!(texture("sprite("), Texture::default());
        for name in [
            "folder",
            "open_file",
            "remove",
            "remove_file",
            "edit_file",
            "right",
            "resize_bottom_right",
        ] {
            assert_ne!(icon(name), Texture::default(), "{name}");
        }
    }
}
