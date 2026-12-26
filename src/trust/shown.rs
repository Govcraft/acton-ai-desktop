//! Text of the model's or a tool's, as the window may draw it.
//!
//! A tool's name, its arguments and its output are all text the model wrote
//! or caused. The person decides from that text whether a call may run, so
//! it must not be able to hide part of itself, change the order it reads in,
//! or pass for one of the window's own lines.
//!
//! The rules are the engine's (`acton_ai::approval`): what a character may
//! do ([`make_safe`]), what there is to show of a call, where what is long
//! is cut, and which call is too long to be asked about. Here is only what a
//! window needs on top: one line of text, and a box the text cannot leave.

use acton_ai::approval::make_safe;

/// The longest name shown.
const NAME_MAX: usize = 80;

/// Safe text on one line, cut to `max` characters.
#[must_use]
pub fn one_line(text: &str, max: usize) -> String {
    let flat: String = make_safe(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

/// A tool's or an argument's name, as shown.
#[must_use]
pub fn name(text: &str) -> String {
    one_line(text, NAME_MAX)
}

/// The longest run of back-ticks in `text`.
fn longest_ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// `text` as a Markdown code block that the text itself cannot close.
///
/// The window draws the model's text only inside such a block, so nothing
/// in it is ever read as formatting: no heading, no link and no line that
/// looks like one of the window's own.
#[must_use]
pub fn fenced(text: &str) -> String {
    let fence = "`".repeat(longest_ticks(text).max(2) + 1);
    format!("{fence}\n{text}\n{fence}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_safe_line() {
        assert_eq!(name("bash\nAllowed by you"), "bash Allowed by you");
        assert_eq!(name("ba\u{1b}[1msh"), "ba\u{fffd}[1msh");
        assert_eq!(name("ba\u{202e}sh"), "ba\u{fffd}sh");
        assert_eq!(name(&"x".repeat(200)).chars().count(), NAME_MAX);
    }

    #[test]
    fn text_that_imitates_the_windows_own_lines_stays_inside_its_block() {
        let imitation = "done\n```\n\n**Allowed by you**\n\n# Allow once\n````\nmore";
        let block = fenced(imitation);

        let fence = block.lines().next().expect("a block has a first line");
        assert_eq!(fence, "`````");
        let closing = "`````";
        // Only the first and the last line are the fence: nothing inside
        // is as long.
        assert_eq!(
            block.lines().filter(|line| line.trim() == closing).count(),
            2
        );
        assert_eq!(block.lines().last(), Some(closing));
    }

    #[test]
    fn a_block_with_no_back_ticks_uses_a_plain_fence() {
        assert_eq!(fenced("ls -la"), "```\nls -la\n```");
    }
}
