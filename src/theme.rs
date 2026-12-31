//! Every color, type size and distance the window uses.
//!
//! This is the one place the look lives. The values are the shared Acton AI
//! brand tokens ("Record with receipts", `tokens.json`), which
//! the terminal chat and the website use too. When the tokens change, this
//! file changes and nothing else does.
//!
//! The window never names a color or a size itself. It asks for a role: the
//! ground of the conversation, quiet text, the receipt's type.

use std::borrow::Cow;
use std::rc::Rc;

use acton_ai::code;
use acton_ai::shell::Color;
use gpui_kit::component::highlighter::HighlightThemeStyle;
use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode};
use gpui_kit::{
    App, FontWeight, HighlightStyle, Hsla, Pixels, SharedString, Styled, WindowAppearance, px, rgb,
};

/// The family for text a person or the model wrote.
pub const SANS: &str = "IBM Plex Sans";

/// The family for anything the machine wrote: receipts, ids, the status row.
pub const MONO: &str = "IBM Plex Mono";

/// The fonts shipped inside the app, under the SIL Open Font License 1.1
/// (`assets/fonts/OFL.txt`).
const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Italic.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Bold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"),
    include_bytes!("../assets/fonts/IBMPlexMono-Medium.ttf"),
    include_bytes!("../assets/fonts/IBMPlexMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexMono-Bold.ttf"),
];

/// One color for each role, as `0xRRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Swatch {
    bg: u32,
    side: u32,
    surf: u32,
    inset: u32,
    line: u32,
    bar: u32,
    text: u32,
    mute: u32,
    brand: u32,
    fill: u32,
    onfill: u32,
    ink: u32,
    ok: u32,
    bad: u32,
    warn: u32,
    select: u32,
}

const DARK: Swatch = Swatch {
    bg: 0x14_13_18,
    side: 0x0F_0E_13,
    surf: 0x1C_1B_22,
    inset: 0x0F_0E_13,
    line: 0x30_2E_3A,
    bar: 0x3A_38_46,
    text: 0xEC_EB_F2,
    mute: 0xA3_A0_B2,
    brand: 0x87_5F_FF,
    fill: 0x6D_45_E8,
    onfill: 0xFF_FF_FF,
    ink: 0xB3_A0_FF,
    ok: 0x5F_D0_8A,
    bad: 0xFF_80_78,
    warn: 0xE5_B8_4B,
    select: 0x2E_25_59,
};

const LIGHT: Swatch = Swatch {
    bg: 0xFA_FA_FB,
    side: 0xF1_F1_F4,
    surf: 0xFF_FF_FF,
    inset: 0xF1_F1_F4,
    line: 0xD9_D9_E1,
    bar: 0xD2_D2_DC,
    text: 0x17_16_1C,
    mute: 0x5D_5B_6B,
    brand: 0x87_5F_FF,
    fill: 0x6D_45_E8,
    onfill: 0xFF_FF_FF,
    ink: 0x5B_34_D6,
    ok: 0x15_7A_45,
    bad: 0xB8_32_2A,
    warn: 0x8A_5A_00,
    select: 0xF0_EC_FF,
};

/// The colors of the window, by role.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Ground of the conversation.
    pub bg: Hsla,
    /// Sidebar and title bar.
    pub side: Hsla,
    /// Cards, buttons, the input box.
    pub surf: Hsla,
    /// Hairlines and borders.
    pub line: Hsla,
    /// A stronger border, and the receipt's dashed rule.
    pub bar: Hsla,
    /// Text.
    pub text: Hsla,
    /// Quiet text: labels, times, counts.
    pub mute: Hsla,
    /// The wordmark and marks. Never small text.
    pub brand: Hsla,
    /// Violet as text: turn numbers, links, inline code.
    pub ink: Hsla,
    /// Passed, allowed.
    pub ok: Hsla,
    /// Failed.
    pub bad: Hsla,
    /// Needs the person, or was cut short.
    pub warn: Hsla,
}

impl Palette {
    /// A faint ground in `color`, for a line that is marked by it and still
    /// has to be read.
    #[must_use]
    pub fn wash(self, color: Hsla) -> Hsla {
        color.opacity(0.14)
    }

    /// The color for text a command asked to have in `color`: the one of
    /// the window's own that is nearest to it in kind. A program picks its
    /// colors for a terminal's ground and not for this one, and every
    /// color here can be read on every ground the window has.
    #[must_use]
    pub const fn terminal(self, color: Color) -> Hsla {
        match kind(color) {
            Kind::Plain => self.text,
            Kind::Quiet => self.mute,
            Kind::Red => self.bad,
            Kind::Yellow => self.warn,
            Kind::Green => self.ok,
            Kind::Blue => self.ink,
        }
    }

    /// How a part of the code in an answer looks. `None` for one that looks
    /// like the rest of it.
    #[must_use]
    pub fn code(self, kind: code::Kind) -> Option<HighlightStyle> {
        let color = match kind {
            code::Kind::Keyword | code::Kind::Name | code::Kind::Position => self.ink,
            code::Kind::Quoted | code::Kind::Added => self.ok,
            code::Kind::Number => self.warn,
            code::Kind::Comment => self.mute,
            code::Kind::Removed => self.bad,
            _ => return None,
        };
        Some(HighlightStyle {
            color: Some(color),
            // What tells the language's own words from the names.
            font_weight: (kind == code::Kind::Keyword).then_some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        })
    }
}

/// What a terminal's color is, as far as the window tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain,
    Quiet,
    Red,
    Yellow,
    Green,
    Blue,
}

const fn kind(color: Color) -> Kind {
    match color {
        Color::Indexed(0 | 8) => Kind::Quiet,
        Color::Indexed(1 | 9) => Kind::Red,
        Color::Indexed(2 | 10) => Kind::Green,
        Color::Indexed(3 | 11) => Kind::Yellow,
        Color::Indexed(4..=6 | 12..=14) => Kind::Blue,
        // The cube of six steps for each of red, green and blue.
        Color::Indexed(index @ 16..=231) => {
            let index = index - 16;
            mixed(step(index / 36), step(index / 6 % 6), step(index % 6))
        }
        Color::Indexed(index @ 232..=255) => {
            let grey = 8 + (index - 232) * 10;
            mixed(grey, grey, grey)
        }
        Color::Rgb(red, green, blue) => mixed(red, green, blue),
        // White, which is what a terminal's text is anyway.
        _ => Kind::Plain,
    }
}

/// How bright one step of the cube is.
const fn step(place: u8) -> u8 {
    if place == 0 { 0 } else { 55 + place * 40 }
}

/// The kind of a mixed color, by which of its parts lead.
const fn mixed(red: u8, green: u8, blue: u8) -> Kind {
    let brightest = largest(red, largest(green, blue));
    let darkest = 255 - largest(255 - red, largest(255 - green, 255 - blue));
    // Too little between the parts to call it a color.
    if brightest - darkest < 40 {
        return if brightest < 160 {
            Kind::Quiet
        } else {
            Kind::Plain
        };
    }
    let halfway = darkest + (brightest - darkest) / 2;
    match (red > halfway, green > halfway, blue > halfway) {
        (true, true, false) => Kind::Yellow,
        (false, true, false) => Kind::Green,
        (true, false, false) => Kind::Red,
        _ => Kind::Blue,
    }
}

const fn largest(one: u8, other: u8) -> u8 {
    if one > other { one } else { other }
}

impl From<Swatch> for Palette {
    fn from(swatch: Swatch) -> Self {
        let color = |hex: u32| Hsla::from(rgb(hex));
        Self {
            bg: color(swatch.bg),
            side: color(swatch.side),
            surf: color(swatch.surf),
            line: color(swatch.line),
            bar: color(swatch.bar),
            text: color(swatch.text),
            mute: color(swatch.mute),
            brand: color(swatch.brand),
            ink: color(swatch.ink),
            ok: color(swatch.ok),
            bad: color(swatch.bad),
            warn: color(swatch.warn),
        }
    }
}

/// The palette for the appearance the app is showing.
#[must_use]
pub fn palette(cx: &App) -> Palette {
    if cx.theme().is_dark() {
        DARK.into()
    } else {
        LIGHT.into()
    }
}

/// A step of the type scale: which family, how large, how heavy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Type {
    family: &'static str,
    size: f32,
    weight: FontWeight,
    line_height: f32,
}

impl Type {
    /// Section labels and key caps.
    pub const LABEL: Self = Self::mono(11.0, FontWeight::SEMIBOLD, 16.0);
    /// The receipt, the status row, counts.
    pub const META: Self = Self::mono(12.0, FontWeight::NORMAL, 18.0);
    /// Margin notes.
    pub const SMALL: Self = Self::sans(12.5, FontWeight::NORMAL, 19.0);
    /// Buttons, lists, the sidebar.
    pub const UI: Self = Self::sans(13.5, FontWeight::NORMAL, 20.0);
    /// A name in a list.
    pub const UI_STRONG: Self = Self::sans(13.5, FontWeight::MEDIUM, 20.0);
    /// Answers.
    pub const BODY: Self = Self::sans(14.5, FontWeight::NORMAL, 22.5);
    /// What the person asked.
    pub const PROMPT: Self = Self::sans(15.0, FontWeight::SEMIBOLD, 23.0);
    /// The name of the chat.
    pub const HEADING: Self = Self::sans(15.0, FontWeight::SEMIBOLD, 22.0);

    const fn sans(size: f32, weight: FontWeight, line_height: f32) -> Self {
        Self {
            family: SANS,
            size,
            weight,
            line_height,
        }
    }

    const fn mono(size: f32, weight: FontWeight, line_height: f32) -> Self {
        Self {
            family: MONO,
            size,
            weight,
            line_height,
        }
    }
}

/// Sets an element's text in a step of the type scale.
pub trait Typeset: Styled + Sized {
    /// Family, size, weight and line height in one call.
    #[must_use]
    fn typeset(self, step: Type) -> Self {
        self.font_family(step.family)
            .text_size(px(step.size))
            .font_weight(step.weight)
            .line_height(px(step.line_height))
    }
}

impl<E: Styled + Sized> Typeset for E {}

/// Distances, from the tokens' spacing scale.
pub mod space {
    use super::{Pixels, px};

    /// 2 px.
    pub const S1: Pixels = px(2.0);
    /// 4 px.
    pub const S2: Pixels = px(4.0);
    /// 8 px.
    pub const S3: Pixels = px(8.0);
    /// 12 px.
    pub const S4: Pixels = px(12.0);
    /// 16 px.
    pub const S5: Pixels = px(16.0);
    /// 24 px.
    pub const S6: Pixels = px(24.0);
    /// 36 px.
    pub const S7: Pixels = px(36.0);
}

/// Fixed sizes of the window's parts.
pub mod size {
    use super::{Pixels, px};

    /// The sidebar of chats.
    pub const SIDEBAR: Pixels = px(244.0);
    /// The margin column for notes beside a turn.
    pub const MARGIN: Pixels = px(236.0);
    /// Corners.
    pub const RADIUS: Pixels = px(3.0);
    /// A status mark: filled when it passed, outlined when it did not.
    pub const MARK: Pixels = px(10.0);
    /// The narrowest window that still shows the margin column.
    pub const MARGIN_FROM: Pixels = px(1120.0);
    /// One square of the wordmark in the title bar.
    pub const WORDMARK_SQUARE: Pixels = px(4.0);
    /// One square of the wordmark on the start screen.
    pub const WORDMARK_SQUARE_LARGE: Pixels = px(9.0);
    /// The room over the code of a block, for its language and its button.
    pub const CODE_HEAD: Pixels = px(36.0);
    /// How far an answer sits in from its question's mark.
    pub const INDENT: Pixels = px(22.0);
    /// The column that says how one of the model's steps stands.
    pub const STEP: Pixels = px(40.0);
    /// The least width the words of a line over the message box get. With less
    /// the buttons go under them.
    pub const NOTE: Pixels = px(240.0);
    /// The most height a text gets that is read before a question about it
    /// is answered. A longer one scrolls.
    pub const READING: Pixels = px(200.0);
    /// The most of the window's height the questions that belong to no answer
    /// take together. More of them scroll.
    pub const QUESTIONS_SHARE: f32 = 0.55;
    /// The most height the list of what is left of deleted chats takes from
    /// the saved ones. A longer one scrolls.
    pub const REMAINS: Pixels = px(160.0);
    /// The most room a note in the sidebar takes, so that the list under it
    /// stays in reach in a low window. What is longer scrolls.
    pub const SIDE_NOTE: Pixels = px(114.0);
    /// The height of a picture beside the message box.
    pub const PICTURE: Pixels = px(56.0);
    /// The most width it takes there.
    pub const PICTURE_WIDEST: Pixels = px(112.0);
    /// The width of the keys and names on the help page.
    pub const HELP_WITH: Pixels = px(210.0);
    /// The most width a page of figures takes, so that a figure stays near
    /// what it is the figure of.
    pub const FIGURES: Pixels = px(640.0);
    /// A column of short figures, such as what something cost.
    pub const COLUMN: Pixels = px(76.0);
    /// The buttons behind the values in the settings, wide enough for the
    /// longest of them, "Set a price", so that all values end at one edge.
    pub const ACTION: Pixels = px(88.0);
    /// A column of longer ones: a share and where it most likely is.
    pub const COLUMN_WIDE: Pixels = px(148.0);
    /// The least width a question's name gets beside what came of it. With
    /// less that goes under the name.
    pub const QUESTION: Pixels = px(160.0);
    /// The place at the end of a row for the button that unfolds it, with
    /// some room between its word and the figure before it.
    pub const COLUMN_FOLD: Pixels = px(60.0);
    /// The narrowest window that shows figures in columns. In a narrower one
    /// they stand under the name of what they are the figures of.
    pub const COLUMNS_FROM: Pixels = px(900.0);
    /// The most of an answer that is shown at once where it is checked.
    pub const ANSWER: Pixels = px(260.0);
    /// The least of it that a low window leaves.
    pub const READING_LEAST: Pixels = px(72.0);
}

fn css(hex: u32) -> SharedString {
    format!("#{hex:06X}").into()
}

/// No color at all, as the component library reads it.
const CLEAR: &str = "#00000000";

/// The component library's theme for one appearance, filled from the roles.
fn config(mode: ThemeMode, swatch: Swatch) -> ThemeConfig {
    let mut config = ThemeConfig::default();
    config.name = if mode.is_dark() {
        "Acton AI Dark".into()
    } else {
        "Acton AI Light".into()
    };
    config.mode = mode;
    config.font_family = Some(SANS.into());
    config.mono_font_family = Some(MONO.into());
    config.mono_font_size = Some(12.5);
    config.radius = Some(3);
    config.radius_lg = Some(3);
    config.shadow = Some(false);

    let colors = &mut config.colors;
    colors.background = Some(css(swatch.bg));
    colors.foreground = Some(css(swatch.text));
    colors.border = Some(css(swatch.line));
    colors.input = Some(css(swatch.line));
    colors.muted = Some(css(swatch.inset));
    colors.muted_foreground = Some(css(swatch.mute));
    colors.accent = Some(css(swatch.surf));
    colors.accent_foreground = Some(css(swatch.text));
    colors.primary = Some(css(swatch.fill));
    colors.primary_hover = Some(css(swatch.brand));
    colors.primary_active = Some(css(swatch.fill));
    colors.primary_foreground = Some(css(swatch.onfill));
    colors.secondary = Some(css(swatch.surf));
    colors.secondary_hover = Some(css(swatch.line));
    colors.secondary_active = Some(css(swatch.bar));
    colors.secondary_foreground = Some(css(swatch.text));
    colors.popover = Some(css(swatch.surf));
    colors.popover_foreground = Some(css(swatch.text));
    colors.ring = Some(css(swatch.brand));
    colors.caret = Some(css(swatch.brand));
    colors.selection = Some(css(swatch.select));
    colors.link = Some(css(swatch.ink));
    colors.link_hover = Some(css(swatch.ink));
    colors.link_active = Some(css(swatch.ink));
    colors.title_bar = Some(css(swatch.side));
    colors.title_bar_border = Some(css(swatch.line));
    colors.sidebar = Some(css(swatch.side));
    colors.sidebar_border = Some(css(swatch.line));
    colors.sidebar_foreground = Some(css(swatch.text));
    colors.table_head = Some(css(swatch.inset));
    colors.table_head_foreground = Some(css(swatch.mute));
    // Only the bar itself shows. A track would be a strip of the page's color
    // on whatever else scrolls, such as the side column.
    colors.scrollbar = Some(CLEAR.into());
    colors.scrollbar_thumb = Some(css(swatch.bar));
    colors.scrollbar_thumb_hover = Some(css(swatch.mute));
    colors.success = Some(css(swatch.ok));
    colors.danger = Some(css(swatch.bad));
    colors.warning = Some(css(swatch.warn));
    config.highlight = Some(editor(swatch));
    config
}

/// How a whole file looks where it is edited. The component library's own
/// look is white in both appearances.
fn editor(swatch: Swatch) -> HighlightThemeStyle {
    let color = |hex| Some(Hsla::from(rgb(hex)));
    let mut style = HighlightThemeStyle::default();
    style.editor_background = color(swatch.bg);
    style.editor_foreground = color(swatch.text);
    style.editor_active_line = color(swatch.inset);
    style.editor_line_number = color(swatch.mute);
    style.editor_active_line_number = color(swatch.text);
    style
}

/// Loads the fonts and gives the component library the brand's look.
///
/// Call it once, after the component library is initialised. The app starts
/// in the appearance the desktop asks for.
pub fn install(cx: &mut App) {
    let fonts = FONTS.iter().copied().map(Cow::Borrowed).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        tracing::warn!(%error, "could not load the built-in fonts");
    }

    let dark = Rc::new(config(ThemeMode::Dark, DARK));
    let light = Rc::new(config(ThemeMode::Light, LIGHT));
    Theme::update(cx, |theme| {
        theme.dark_theme = dark;
        theme.light_theme = light;
        // A long page shows how long it is and where in it the person is.
        theme.scrollbar_mode = ScrollbarMode::Always;
    });
    let mode = match cx.window_appearance() {
        WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
    };
    Theme::change(mode, None, cx);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The dark palette, for a test of something drawn with it.
    pub(crate) fn dark() -> Palette {
        DARK.into()
    }

    /// WCAG relative luminance of an `0xRRGGBB` color.
    fn luminance(hex: u32) -> f64 {
        let channel = |shift: u32| {
            let value = f64::from((hex >> shift) & 0xFF) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(one: u32, other: u32) -> f64 {
        let (one, other) = (luminance(one), luminance(other));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    #[test]
    fn every_text_color_can_be_read_on_every_ground() {
        for swatch in [DARK, LIGHT] {
            let grounds = [swatch.bg, swatch.side, swatch.surf, swatch.inset];
            let texts = [
                swatch.text,
                swatch.mute,
                swatch.ink,
                swatch.ok,
                swatch.bad,
                swatch.warn,
            ];
            for ground in grounds {
                for text in texts {
                    let ratio = contrast(text, ground);
                    assert!(
                        ratio >= 4.5,
                        "{text:06X} on {ground:06X} is only {ratio:.2}:1"
                    );
                }
            }
        }
    }

    #[test]
    fn a_file_is_edited_on_the_ground_of_its_appearance() {
        for (mode, swatch) in [(ThemeMode::Dark, DARK), (ThemeMode::Light, LIGHT)] {
            let style = config(mode, swatch).highlight;
            let ground = style.and_then(|style| style.editor_background);
            assert_eq!(ground, Some(Hsla::from(rgb(swatch.bg))));
        }
    }

    #[test]
    fn selected_text_can_be_read() {
        for swatch in [DARK, LIGHT] {
            for text in [swatch.text, swatch.mute, swatch.ink] {
                let ratio = contrast(text, swatch.select);
                assert!(
                    ratio >= 4.5,
                    "{text:06X} on the selection is only {ratio:.2}:1"
                );
            }
        }
    }

    #[test]
    fn the_primary_button_can_be_read() {
        for swatch in [DARK, LIGHT] {
            assert!(contrast(swatch.onfill, swatch.fill) >= 4.5);
        }
    }

    #[test]
    fn a_terminals_colors_become_the_windows_own() {
        let kinds = |colors: &[Color]| colors.iter().map(|color| kind(*color)).collect::<Vec<_>>();
        assert_eq!(
            kinds(&[
                Color::Indexed(1),
                Color::Indexed(10),
                Color::Indexed(3),
                Color::Indexed(6),
                Color::Indexed(8),
                Color::Indexed(15),
            ]),
            [
                Kind::Red,
                Kind::Green,
                Kind::Yellow,
                Kind::Blue,
                Kind::Quiet,
                Kind::Plain,
            ]
        );
        // The same from the cube, the greys, and as a mixture.
        assert_eq!(
            kinds(&[
                Color::Indexed(196),
                Color::Indexed(46),
                Color::Indexed(226),
                Color::Indexed(21),
                Color::Indexed(240),
                Color::Indexed(255),
                Color::Rgb(255, 165, 0),
                Color::Rgb(200, 40, 40),
            ]),
            [
                Kind::Red,
                Kind::Green,
                Kind::Yellow,
                Kind::Blue,
                Kind::Quiet,
                Kind::Plain,
                Kind::Yellow,
                Kind::Red,
            ]
        );
        for index in 0..=255 {
            let palette = Palette::from(DARK);
            let color = palette.terminal(Color::Indexed(index));
            assert_ne!(color, palette.bg);
        }
    }

    #[test]
    fn a_color_is_written_as_six_hex_digits() {
        assert_eq!(css(0x0F_0E_13).as_ref(), "#0F0E13");
    }
}
