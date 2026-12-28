//! The colors of the code in an answer.
//!
//! The engine tells the parts of a line apart ([`acton_ai::code`]) and the
//! [theme](crate::theme) says how each of them looks. The component library
//! asks for both once for each code block, and again as more of it arrives.

use std::ops::Range;

use acton_ai::code::{CodeBlock, Kind};
use gpui_kit::App;
use gpui_kit::base::{TextViewDefaults, text};
use gpui_kit::component::Theme;

use crate::theme;

/// The parts of `code` that are something in particular, by where they are
/// in it, in bytes. `label` is what stands behind the fence, such as `rust`.
/// There are none in a language nobody knows here.
fn parts(label: &str, code: &str) -> Vec<(Range<usize>, Kind)> {
    let Some(mut block) = CodeBlock::of(label) else {
        return Vec::new();
    };
    let mut start = 0;
    let mut parts = Vec::new();
    for line in code.split_inclusive('\n') {
        let read = block.line(line.trim_end_matches(['\r', '\n']));
        let of_the_code = read
            .into_iter()
            .filter(|part| part.kind != Kind::Plain)
            .map(|part| (start + part.range.start..start + part.range.end, part.kind));
        parts.extend(of_the_code);
        start += line.len();
    }
    parts
}

/// Gives the code in every text of the window its colors. Call it once, after
/// the [theme](crate::theme::install) is there.
///
/// The component library sets anew how a text looks whenever the theme
/// changes, such as from dark to light, and knows nothing of these then.
pub fn install(cx: &mut App) {
    color(cx);
    cx.observe_global::<Theme>(color).detach();
}

fn color(cx: &mut App) {
    let palette = theme::palette(cx);
    TextViewDefaults::global(cx)
        .with_code_block_highlighter(move |block: &text::CodeBlock| {
            let label = block.lang().unwrap_or_default();
            parts(&label, &block.code())
                .into_iter()
                .filter_map(|(range, kind)| Some((range, palette.code(kind)?)))
                .collect()
        })
        .install(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told<'a>(label: &str, code: &'a str) -> Vec<(&'a str, Kind)> {
        let parts = parts(label, code).into_iter();
        parts.map(|(range, kind)| (&code[range], kind)).collect()
    }

    #[test]
    fn each_part_is_found_where_it_is_in_the_whole_code() {
        let code = "// Größe\r\nlet size = \"é\";\n\nlet n = 42;";
        assert_eq!(
            told("rust", code),
            [
                ("// Größe", Kind::Comment),
                ("let", Kind::Keyword),
                ("\"é\"", Kind::Quoted),
                ("let", Kind::Keyword),
                ("42", Kind::Number),
            ]
        );
    }

    #[test]
    fn a_text_over_several_lines_stays_one() {
        let told = told("python", "x = \"\"\"one\ndef two\"\"\"\ndef three(): pass");
        let quoted: String = told
            .iter()
            .filter(|(_, kind)| *kind == Kind::Quoted)
            .map(|(text, _)| *text)
            .collect();
        assert_eq!(quoted, "\"\"\"onedef two\"\"\"");
        let keywords = told.iter().filter(|(_, kind)| *kind == Kind::Keyword);
        assert_eq!(keywords.count(), 2);
    }

    #[test]
    fn code_in_no_known_language_stays_as_it_is() {
        assert_eq!(told("", "let x = 1;"), []);
        assert_eq!(told("brainfuck", "+++"), []);
    }
}
