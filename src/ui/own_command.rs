//! How a command the person ran themself is drawn: what it prints, how it
//! ended, and the line under the message box that says what is about to
//! happen.
//!
//! What a command prints is text of the machine's and is drawn as that. The
//! engine has taken out everything in it that is an instruction to a
//! terminal, and nothing in it is read as formatting.

use std::ops::Range;
use std::sync::Arc;

use acton_ai::shell::{Ending, MARK, Paint, changes_only_its_own_shell, command_in};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    ClipboardItem, Div, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, div, px,
};

use super::calls::{CallKey, Tooling};
use super::format;
use super::transcript::mark;
use crate::chat::{EntryId, Row, RunningView};
use crate::own_command::{Line, Output, Ran};
use crate::theme::{Palette, Type, Typeset as _, size, space};

/// How many lines of the output are shown until the person asks for all.
const TAIL: usize = 24;

/// How much text those have at most, in bytes.
const TAIL_BYTES: usize = 8 * 1024;

/// The command, behind the mark it was sent with.
pub(super) fn command(command: &str, palette: Palette) -> Div {
    h_flex()
        .items_start()
        .typeset(Type::PROMPT)
        .child(
            div()
                .w(size::INDENT)
                .flex_none()
                .text_color(palette.ink)
                .child(SharedString::from(MARK.to_string())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(SharedString::from(command.to_owned())),
        )
}

/// A command that runs: what it has printed so far.
pub(super) fn running(
    running: &RunningView,
    turn: usize,
    tooling: &Tooling,
    palette: Palette,
) -> Div {
    let lines: Vec<Arc<Line>> = running
        .output
        .lines
        .iter()
        .chain(&running.partial)
        .cloned()
        .collect();
    if lines.is_empty() {
        return quiet("Nothing printed yet.", palette);
    }
    let output = Output {
        lines: lines.into(),
        dropped: running.output.dropped,
    };
    printed(&running.id, &output, turn, tooling, palette)
}

/// A command that is over: what it printed, how it ended, and what the
/// person may not expect of it.
pub(super) fn ran(row: &Row, ran: &Ran, turn: usize, tooling: &Tooling, palette: Palette) -> Div {
    let output = if ran.output.lines.is_empty() {
        quiet("It printed nothing.", palette)
    } else {
        printed(&row.id, &ran.output, turn, tooling, palette)
    };
    v_flex()
        .gap(space::S4)
        .child(output)
        .children(
            stays_behind(&row.text, ran.ending.as_ref()).then(|| quiet(STAYS_BEHIND, palette)),
        )
        .child(ended(ran, palette))
}

fn quiet(text: &'static str, palette: Palette) -> Div {
    div()
        .pl(size::INDENT)
        .typeset(Type::SMALL)
        .text_color(palette.mute)
        .child(text)
}

/// What to know about a command such as `cd docs`.
const STAYS_BEHIND: &str = "Every command starts in this chat's folder, so this does not carry \
                            over to the next one. Put what follows on the same line: \
                            !cd docs && ls";

/// Whether a command changed nothing but the shell it ran in, which is
/// gone with it.
fn stays_behind(command: &str, ending: Option<&Ending>) -> bool {
    ending == Some(&Ending::Exited(Some(0))) && changes_only_its_own_shell(command)
}

/// The output in a box, its end first when it is long, with the buttons
/// for the rest of it and for a copy.
fn printed(id: &EntryId, output: &Output, turn: usize, tooling: &Tooling, palette: Palette) -> Div {
    let key: CallKey = format!("{id}-output").into();
    let whole = tooling.whole.contains(&key);
    let start = tail(&output.lines);
    let shown = if whole {
        text(output.lines.iter().map(|line| (**line).clone()), palette)
    } else {
        let lines = output.lines.iter().skip(start);
        text(lines.map(|line| cut(line, TAIL_BYTES)), palette)
    };
    let folds = start > 0 || output.lines.iter().any(|line| line.text.len() > TAIL_BYTES);
    let extent = folds.then(|| {
        let (label, says) = if whole {
            ("Show less", "Show less of the output")
        } else {
            ("Show all", "Show all of the output")
        };
        let window = tooling.window.clone();
        let key = key.clone();
        Button::new(SharedString::from(format!("{key}-extent")))
            .label(label)
            .accessibility_label(format!("{says}: turn {turn}"))
            .outline()
            .xsmall()
            .on_click(move |_, _, cx| {
                // Fails only when the window has closed.
                let _ = window.update(cx, |this, cx| this.unfold(key.clone(), Some(turn), cx));
            })
    });
    let copied = output.clone();
    let copy = Button::new(SharedString::from(format!("{key}-copy")))
        .label("Copy")
        .accessibility_label(format!("Copy the output: turn {turn}"))
        .outline()
        .xsmall()
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.text()));
        });
    v_flex()
        .pl(size::INDENT)
        .gap(space::S3)
        .children(before(output, if whole { 0 } else { start }).map(|says| {
            div()
                .typeset(Type::SMALL)
                .text_color(palette.mute)
                .child(says)
        }))
        .child(
            div()
                .w_full()
                .min_w_0()
                .px(space::S4)
                .py(space::S3)
                .rounded(size::RADIUS)
                .bg(palette.surf)
                .border_1()
                .border_color(palette.line)
                .typeset(Type::META)
                .child(shown),
        )
        .child(h_flex().gap(space::S3).children(extent).child(copy))
}

/// Where the part of the output that is shown at first begins: the last
/// lines, as many as fit.
fn tail(lines: &[Arc<Line>]) -> usize {
    let fits = lines
        .iter()
        .rev()
        .take(TAIL)
        .scan(0, |bytes: &mut usize, line| {
            *bytes += line.text.len();
            Some(*bytes)
        })
        .enumerate()
        .take_while(|(place, bytes)| *place == 0 || *bytes <= TAIL_BYTES)
        .count();
    lines.len() - fits
}

/// A line with no more than `most` bytes of its text.
fn cut(line: &Line, most: usize) -> Line {
    if line.text.len() <= most {
        return line.clone();
    }
    let end = line.text.floor_char_boundary(most);
    Line {
        text: format!("{}…", &line.text[..end]),
        looks: line
            .looks
            .iter()
            .filter(|(place, _)| place.start < end)
            .map(|(place, paint)| (place.start..place.end.min(end), *paint))
            .collect(),
    }
}

/// What stands above the output when there was more before it.
fn before(output: &Output, folded: usize) -> Option<String> {
    let lines = |count: usize| {
        let number = format::count(u64::try_from(count).unwrap_or(u64::MAX));
        format!("{number} {}", if count == 1 { "line" } else { "lines" })
    };
    let hidden = (folded > 0).then(|| format!("{} before this.", lines(folded)));
    let gone = (output.dropped > 0)
        .then(|| format!("The first {} are not kept here.", lines(output.dropped)));
    let says: Vec<String> = hidden.into_iter().chain(gone).collect();
    (!says.is_empty()).then(|| says.join(" "))
}

/// The lines as one text, each part in the look the command gave it.
fn text(lines: impl Iterator<Item = Line>, palette: Palette) -> StyledText {
    let (text, looks) = joined(lines);
    let styles = looks
        .into_iter()
        .map(|(place, paint)| (place, style(paint, palette)));
    StyledText::new(text).with_highlights(styles)
}

/// The lines as one text, and where in it each look applies.
fn joined(lines: impl Iterator<Item = Line>) -> (String, Vec<(Range<usize>, Paint)>) {
    lines.enumerate().fold(
        (String::new(), Vec::new()),
        |(mut all, mut looks), (place, line)| {
            if place > 0 {
                all.push('\n');
            }
            let from = all.len();
            all.push_str(&line.text);
            looks.extend(
                line.looks
                    .into_iter()
                    .map(|(at, paint)| (from + at.start..from + at.end, paint)),
            );
            (all, looks)
        },
    )
}

/// How the window shows a look a command asked for. On a ground of its own
/// the text is the window's plain one, which can be read on all of them.
fn style(paint: Paint, palette: Palette) -> HighlightStyle {
    let color = |color| palette.terminal(color);
    let ink = paint.ink.map(color);
    let ground = if paint.inverse {
        Some(ink.unwrap_or(palette.text))
    } else {
        paint.ground.map(color)
    };
    let text: Option<Hsla> = match (ground, ink) {
        (Some(_), _) => Some(palette.text),
        (None, Some(ink)) => Some(ink),
        (None, None) => paint.faint.then_some(palette.mute),
    };
    HighlightStyle {
        color: text,
        background_color: ground.map(|ground| palette.wash(ground)),
        font_weight: paint.bold.then_some(FontWeight::SEMIBOLD),
        font_style: paint.italic.then_some(FontStyle::Italic),
        underline: paint.underline.then(|| UnderlineStyle {
            thickness: px(1.0),
            ..UnderlineStyle::default()
        }),
        strikethrough: paint.struck.then(|| StrikethroughStyle {
            thickness: px(1.0),
            ..StrikethroughStyle::default()
        }),
        ..HighlightStyle::default()
    }
}

/// How a command ended, between two dashed rules like the receipt of an
/// answer.
fn ended(ran: &Ran, palette: Palette) -> Div {
    let (mark, color) = match &ran.ending {
        Some(Ending::Exited(Some(0))) => (mark(palette.ok, true), palette.mute),
        None | Some(Ending::Stopped | Ending::NeedsTerminal) => {
            (mark(palette.warn, false), palette.mute)
        }
        Some(_) => (mark(palette.bad, false), palette.bad),
    };
    h_flex()
        .ml(size::INDENT)
        .py(space::S3)
        .gap(space::S3)
        .items_center()
        .border_t_1()
        .border_b_1()
        .border_dashed()
        .border_color(palette.bar)
        .typeset(Type::META)
        .text_color(color)
        .child(mark)
        .child(div().flex_1().min_w_0().child(ended_line(ran)))
}

fn ended_line(ran: &Ran) -> String {
    let how = match &ran.ending {
        Some(Ending::Exited(Some(code))) => format!("exit code {code}"),
        Some(Ending::Exited(None)) => "ended by a signal".to_owned(),
        Some(Ending::Stopped) => "stopped by you".to_owned(),
        Some(Ending::NeedsTerminal) => {
            "stopped: it needs a whole terminal, which it does not have here".to_owned()
        }
        Some(Ending::Busy) => "not run: another command was still running".to_owned(),
        Some(Ending::Failed(why)) => format!("not run: {why}"),
        Some(_) => "ended".to_owned(),
        None => "how it ended is not on record".to_owned(),
    };
    let left_out = (ran.left_out > 0).then(|| {
        let count = format::count(u64::try_from(ran.left_out).unwrap_or(u64::MAX));
        let lines = if ran.left_out == 1 { "line" } else { "lines" };
        format!("the model is not given {count} {lines} of it")
    });
    [how]
        .into_iter()
        .chain(ran.took.map(format::clock))
        .chain(left_out)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What the line under the message box says while a command is typed in it.
/// `None` for anything else.
pub(super) fn drafted(draft: &str, folder: &str, working: bool) -> Option<String> {
    let when = if working { " when this is done," } else { "" };
    command_in(draft.trim()).map(|_| {
        format!(
            "Your own command. It runs{when} as you in {folder}, without asking, and the model \
             reads the result with your next message."
        )
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use acton_ai::shell::Color;

    use super::*;
    use crate::own_command::BYTES_MAX;

    fn output(lines: usize) -> Output {
        let lines: Vec<String> = (0..lines).map(|line| line.to_string()).collect();
        Output::plain(lines.iter().map(String::as_str))
    }

    fn over(ending: Option<Ending>) -> Ran {
        Ran {
            output: Output::default(),
            ending,
            left_out: 0,
            took: Some(Duration::from_secs(64)),
        }
    }

    #[test]
    fn a_long_output_shows_its_end_first() {
        assert_eq!(tail(&output(3).lines), 0);
        assert_eq!(tail(&output(TAIL).lines), 0);
        assert_eq!(tail(&output(100).lines), 100 - TAIL);
        let long = "x".repeat(TAIL_BYTES);
        assert_eq!(tail(&Output::plain(["a", &long, "b"]).lines), 2);
        // One line is always shown, or the start of it.
        let huge = "é".repeat(BYTES_MAX);
        let only = Output::plain([huge.as_str()]);
        assert_eq!(tail(&only.lines), 0);
        assert!(cut(&only.lines[0], TAIL_BYTES).text.len() <= TAIL_BYTES + '…'.len_utf8());
    }

    #[test]
    fn what_is_not_shown_is_said() {
        assert_eq!(before(&output(3), 0), None);
        assert_eq!(
            before(&output(3), 1).as_deref(),
            Some("1 line before this.")
        );
        let mut long = output(3);
        long.dropped = 1_200;
        assert_eq!(
            before(&long, 76).as_deref(),
            Some("76 lines before this. The first 1,200 lines are not kept here.")
        );
    }

    #[test]
    fn a_look_keeps_its_place_when_the_lines_are_joined() {
        let mut bold = Paint::default();
        bold.bold = true;
        let mut second = Line::plain("two");
        second.looks.push((0..3, bold));
        let (text, looks) = joined([Line::plain("one"), second].into_iter());
        assert_eq!(text, "one\ntwo");
        assert_eq!(looks, [(4..7, bold)]);
    }

    #[test]
    fn text_on_a_ground_of_its_own_is_the_plain_one() {
        let palette = crate::theme::tests::dark();
        let red = {
            let mut paint = Paint::default();
            paint.ink = Some(Color::Indexed(1));
            paint
        };
        assert_eq!(style(red, palette).color, Some(palette.bad));
        assert_eq!(style(red, palette).background_color, None);
        let mut inverse = red;
        inverse.inverse = true;
        assert_eq!(style(inverse, palette).color, Some(palette.text));
        assert_eq!(
            style(inverse, palette).background_color,
            Some(palette.wash(palette.bad))
        );
        let mut faint = Paint::default();
        faint.faint = true;
        assert_eq!(style(faint, palette).color, Some(palette.mute));
    }

    #[test]
    fn the_line_under_the_output_says_how_it_ended() {
        assert_eq!(
            ended_line(&over(Some(Ending::Exited(Some(0))))),
            "exit code 0 · 1:04"
        );
        assert_eq!(
            ended_line(&over(Some(Ending::Stopped))),
            "stopped by you · 1:04"
        );
        assert_eq!(
            ended_line(&over(Some(Ending::Failed("no shell".to_owned())))),
            "not run: no shell · 1:04"
        );
        let restored = Ran {
            took: None,
            left_out: 12,
            ..over(None)
        };
        assert_eq!(
            ended_line(&restored),
            "how it ended is not on record · the model is not given 12 lines of it"
        );
    }

    #[test]
    fn a_command_that_only_moved_says_that_it_does_not_last() {
        let ended = Ending::Exited(Some(0));
        assert!(stays_behind("cd docs", Some(&ended)));
        assert!(!stays_behind("cd docs && ls", Some(&ended)));
        assert!(!stays_behind("cd docs", Some(&Ending::Exited(Some(1)))));
        assert!(!stays_behind("cd docs", None));
    }

    #[test]
    fn a_draft_that_is_a_command_says_what_will_happen() {
        assert_eq!(drafted("list the files", "~/code", false), None);
        assert_eq!(drafted("what does !important mean?", "~/code", false), None);
        let says = drafted(" !ls", "~/code", false).expect("a command");
        assert!(says.contains("runs as you in ~/code"), "{says}");
        assert!(drafted("!", "~/code", false).is_some());
        let says = drafted("!ls", "~/code", true).expect("a command");
        assert!(says.contains("runs when this is done"), "{says}");
    }
}
