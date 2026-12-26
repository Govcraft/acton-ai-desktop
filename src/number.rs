//! A number that is one.
//!
//! A decimal setting, such as a provider's temperature, crosses the app as
//! this: read from what a setup file writes or from what the person typed,
//! and handed to the engine as it is. That it is a number also makes two
//! of them comparable like any other value of a state.
//!
//! The range a setting takes is in the engine's list of settings. The
//! engine's keeper does not hold a change to it, so the settings page
//! does before it asks ([`Finite::within`]).

use std::fmt;

/// A number that is neither infinite nor "not a number".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finite(f64);

// No value in here is "not a number", so each equals itself.
impl Eq for Finite {}

impl Finite {
    /// `value` as a number. `None` for what is not one.
    #[must_use]
    pub fn new(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self(value))
    }

    /// A number as a setup file writes it or a person types it: `0.2`.
    #[must_use]
    pub fn written(text: &str) -> Option<Self> {
        text.trim().parse().ok().and_then(Self::new)
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }

    /// Whether the number is no less than `least` and no more than
    /// `most`.
    #[must_use]
    pub fn within(self, least: Self, most: Self) -> bool {
        least.0 <= self.0 && self.0 <= most.0
    }
}

impl fmt::Display for Finite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_read_as_it_is_written() {
        assert_eq!(Finite::written("0.2").map(Finite::get), Some(0.2));
        assert_eq!(Finite::written(" 1 ").map(Finite::get), Some(1.0));
        assert_eq!(Finite::written("-0.5").map(Finite::get), Some(-0.5));
        assert_eq!(Finite::written("\"warm\""), None);
        assert_eq!(Finite::written(""), None);
    }

    #[test]
    fn what_is_not_a_number_is_not_taken() {
        assert_eq!(Finite::written("nan"), None);
        assert_eq!(Finite::written("inf"), None);
        assert_eq!(Finite::new(f64::INFINITY), None);
        assert_eq!(Finite::new(f64::NAN), None);
    }

    #[test]
    fn a_range_takes_its_ends_and_nothing_past_them() {
        let number = |written| Finite::written(written).expect("a number");
        let (least, most) = (number("0"), number("2"));

        for inside in ["0", "0.7", "2", "2.0"] {
            assert!(number(inside).within(least, most), "{inside}");
        }
        for outside in ["-0.1", "2.01", "5"] {
            assert!(!number(outside).within(least, most), "{outside}");
        }
    }

    #[test]
    fn a_number_reads_without_a_needless_fraction() {
        assert_eq!(
            Finite::new(2.0).map(|two| two.to_string()),
            Some("2".to_owned())
        );
        assert_eq!(
            Finite::new(0.7).map(|some| some.to_string()),
            Some("0.7".to_owned())
        );
    }
}
