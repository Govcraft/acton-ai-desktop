//! What a project or a task may use, as a person types it: an amount in
//! dollars, a number of tokens, or both.
//!
//! Pure functions. A front end has the fields.

use acton_ai::accounting::Allowance;

/// A limit as it is typed. A field that is empty sets none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Typed {
    /// The amount in dollars.
    pub dollars: String,
    /// The number of tokens.
    pub tokens: String,
}

/// Which field can't be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// The amount in dollars.
    Dollars,
    /// The number of tokens.
    Tokens,
}

/// A millionth of a dollar has this many decimals.
const DECIMALS: usize = 6;

impl Typed {
    /// `limit` as somebody types it.
    #[must_use]
    pub fn from(limit: Allowance) -> Self {
        Self {
            dollars: limit.microusd.map(in_dollars).unwrap_or_default(),
            tokens: limit
                .tokens
                .map(|most| most.to_string())
                .unwrap_or_default(),
        }
    }

    /// The limit that this is.
    ///
    /// # Errors
    ///
    /// Names the first field that is no amount, or nothing at all: a limit of
    /// zero lets nobody begin.
    pub fn read(&self) -> Result<Allowance, Unread> {
        let read = |typed: &str, reads: fn(&str) -> Option<u64>, field| match typed.trim() {
            "" => Ok(None),
            typed => match reads(typed) {
                None | Some(0) => Err(field),
                most => Ok(most),
            },
        };
        Ok(Allowance {
            microusd: read(&self.dollars, microusd, Unread::Dollars)?,
            tokens: read(&self.tokens, whole, Unread::Tokens)?,
        })
    }
}

/// `5` or `2.50` for an amount in millionths of a dollar.
fn in_dollars(microusd: u64) -> String {
    let (whole, part) = (microusd / 1_000_000, microusd % 1_000_000);
    if part == 0 {
        return whole.to_string();
    }
    let part = format!("{part:0DECIMALS$}");
    let part = part.trim_end_matches('0');
    format!("{whole}.{part:0<2}")
}

/// An amount in dollars, such as `5`, `$2.50` or `1,000`.
fn microusd(typed: &str) -> Option<u64> {
    let typed = typed.strip_prefix('$').unwrap_or(typed).trim_start();
    let (dollars, part) = typed.split_once('.').unwrap_or((typed, "0"));
    let is_part = (1..=DECIMALS).contains(&part.len()) && is_digits(part);
    let part: u64 = format!("{part:0<DECIMALS$}").parse().ok()?;
    let dollars = whole(dollars)?.checked_mul(1_000_000)?;
    dollars.checked_add(part).filter(|_| is_part)
}

/// A whole number, with or without commas between its thousands. A comma
/// anywhere else is no comma for thousands, so `2,50` is refused and not
/// read as 250.
fn whole(typed: &str) -> Option<u64> {
    let mut groups = typed.split(',');
    let first = groups.next()?;
    let is_grouped = typed.contains(',');
    let mut fits = is_digits(first) && (!is_grouped || first.len() <= 3);
    let mut digits = first.to_owned();
    for group in groups {
        fits &= group.len() == 3 && is_digits(group);
        digits.push_str(group);
    }
    digits.parse().ok().filter(|_| fits)
}

fn is_digits(typed: &str) -> bool {
    !typed.is_empty() && typed.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dollars(typed: &str) -> Result<Option<u64>, Unread> {
        let typed = Typed {
            dollars: typed.to_owned(),
            ..Typed::default()
        };
        typed.read().map(|limit| limit.microusd)
    }

    #[test]
    fn amounts_are_read_as_people_type_them() {
        assert_eq!(dollars(""), Ok(None));
        assert_eq!(dollars(" 5 "), Ok(Some(5_000_000)));
        assert_eq!(dollars("$2.50"), Ok(Some(2_500_000)));
        assert_eq!(dollars("0.000001"), Ok(Some(1)));
        assert_eq!(dollars("1,250.5"), Ok(Some(1_250_500_000)));
        let tokens = Typed {
            tokens: "2,000,000".to_owned(),
            ..Typed::default()
        };
        assert_eq!(tokens.read().map(|limit| limit.tokens), Ok(Some(2_000_000)));
    }

    #[test]
    fn what_could_mean_another_amount_is_refused() {
        for typed in [
            "2,50",
            "0",
            "0.00",
            "-1",
            "1.",
            ".",
            "five",
            "1e3",
            "1,0000",
            "1.0000001",
            "1.2.3",
            "99999999999999999999",
        ] {
            assert_eq!(dollars(typed), Err(Unread::Dollars), "{typed}");
        }
        let tokens = Typed {
            tokens: "1.5".to_owned(),
            ..Typed::default()
        };
        assert_eq!(tokens.read(), Err(Unread::Tokens));
    }

    #[test]
    fn a_limit_comes_back_as_it_was_typed() {
        for typed in ["5", "2.50", "0.125", "1000"] {
            let limit = Allowance {
                microusd: dollars(typed).expect("an amount"),
                tokens: Some(700),
            };
            let again = Typed::from(limit);
            assert_eq!(
                (again.dollars.as_str(), again.tokens.as_str()),
                (typed, "700")
            );
        }
    }
}
