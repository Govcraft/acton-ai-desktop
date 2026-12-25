//! The Acton AI wordmark.
//!
//! The name is drawn, never typed: block letters on a grid of squares, the
//! same letters the terminal chat prints as its banner. ACTON is in the brand
//! violet and AI in the text color.

use gpui_kit::{Div, Hsla, ParentElement as _, Pixels, Styled as _, div, px};

/// The letters, one character for each square of the grid.
const LETTERS: [&str; 4] = [
    " ## ### ### ### #  #   ## #",
    "# # #    #  # # ## #  # # #",
    "### #    #  # # # ##  ### #",
    "# # ###  #  ### #  #  # # #",
];

/// The column where AI begins.
const SECOND_WORD: usize = 22;

/// A run of filled squares in one row of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    row: usize,
    column: usize,
    length: usize,
}

impl Run {
    const fn is_second_word(self) -> bool {
        self.column >= SECOND_WORD
    }
}

/// The filled runs of one row.
fn runs_in(row: usize, squares: &str) -> Vec<Run> {
    squares
        .char_indices()
        .filter(|(_, square)| *square == '#')
        .fold(Vec::new(), |mut runs: Vec<Run>, (column, _)| {
            match runs.last_mut() {
                Some(run) if run.column + run.length == column => run.length += 1,
                _ => runs.push(Run {
                    row,
                    column,
                    length: 1,
                }),
            }
            runs
        })
}

/// Every filled run of the wordmark.
fn runs() -> Vec<Run> {
    LETTERS
        .iter()
        .enumerate()
        .flat_map(|(row, squares)| runs_in(row, squares))
        .collect()
}

/// A count of squares as a length. The grid is 27 by 4, so it always fits.
fn squares(count: usize) -> f32 {
    u16::try_from(count).map_or(0.0, f32::from)
}

/// The wordmark on squares of the given size, with ACTON in `brand` and AI
/// in `text`. Whole pixels keep its edges sharp.
pub fn wordmark(square: Pixels, brand: Hsla, text: Hsla) -> Div {
    let square = f32::from(square);
    let across = LETTERS[0].len();
    div()
        .relative()
        .flex_none()
        .w(px(squares(across) * square))
        .h(px(squares(LETTERS.len()) * square))
        .children(runs().into_iter().map(|run| {
            div()
                .absolute()
                .left(px(squares(run.column) * square))
                .top(px(squares(run.row) * square))
                .w(px(squares(run.length) * square))
                .h(px(square))
                .bg(if run.is_second_word() { text } else { brand })
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_as_wide_as_the_grid() {
        assert!(LETTERS.iter().all(|row| row.len() == LETTERS[0].len()));
    }

    #[test]
    fn the_runs_cover_exactly_the_filled_squares() {
        let filled: usize = LETTERS.iter().map(|row| row.matches('#').count()).sum();
        let covered: usize = runs().iter().map(|run| run.length).sum();

        assert_eq!(covered, filled);
    }

    #[test]
    fn a_gap_ends_a_run() {
        assert_eq!(
            runs_in(0, " ## #"),
            vec![
                Run {
                    row: 0,
                    column: 1,
                    length: 2
                },
                Run {
                    row: 0,
                    column: 4,
                    length: 1
                },
            ]
        );
    }

    #[test]
    fn the_two_words_do_not_touch() {
        assert!(LETTERS.iter().all(|row| {
            row.as_bytes()[SECOND_WORD - 1] == b' ' && row.as_bytes()[SECOND_WORD - 2] == b' '
        }));
        assert!(runs().iter().any(|run| run.is_second_word()));
        assert!(runs().iter().any(|run| !run.is_second_word()));
    }
}
