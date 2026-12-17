//! The colours of the text roles that viewer plugins mark in a page (the plugin API's
//! `viewer::STYLE_*` spans), shared by the viewers and the text comparison.
use crate::ViewerAppearance;

/// The role numbers of the plugin API's `viewer::STYLE_*` constants that paint in a
/// colour of their own. The viewer engine checks at compile time that they match the API.
pub mod text_role {
    pub const KEYWORD: u16 = 1;
    pub const STRING: u16 = 2;
    pub const COMMENT: u16 = 3;
    pub const NUMBER: u16 = 4;
    pub const TYPE: u16 = 5;
    pub const FUNCTION: u16 = 6;
    pub const HEADING: u16 = 8;
    pub const LINK: u16 = 9;
    pub const INVALID: u16 = 11;
}

/// The colour that text and document pages paint a role with in `appearance`; plain
/// text, operators, code and unknown roles use the foreground. Role colours keep the
/// contrast of [`content_minimum`](crate::content_minimum) against the background: 5:1,
/// or 7:1 in the Contrast and High Contrast themes.
pub fn text_role_color(role: u16, appearance: &ViewerAppearance) -> [u8; 4] {
    let tint = match role {
        text_role::KEYWORD | text_role::HEADING => appearance.accent,
        text_role::STRING => [150, 220, 95, 255],
        text_role::COMMENT => [130, 162, 210, 255],
        text_role::NUMBER => [255, 160, 90, 255],
        text_role::TYPE => [255, 190, 80, 255],
        text_role::FUNCTION | text_role::LINK => [90, 190, 255, 255],
        text_role::INVALID => [255, 105, 105, 255],
        _ => return appearance.foreground,
    };
    let rgb = |color: [u8; 4]| [color[0], color[1], color[2]];
    let background = rgb(appearance.background);
    let minimum = crate::content_minimum(rgb(appearance.foreground), background);
    let color = crate::readable_rgb_at(rgb(tint), background, minimum);
    [color[0], color[1], color[2], 255]
}
