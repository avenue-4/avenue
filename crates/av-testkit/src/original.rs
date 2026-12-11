//! `original!`: the citation of a contract test (docs/CONTRACT-TESTS.md).

use std::fmt;

/// What the original does: the function that does it and the fact the test checks.
#[derive(Clone, Copy, Debug)]
pub struct Original {
    pub symbol: &'static str,
    pub fact: &'static str,
}

/// Builds an [`Original`] for the assert messages of a contract test (`assert!(cond, "{o}")`).
/// Only string literals are accepted, so tools can read the citations without compiling.
#[macro_export]
macro_rules! original {
    ($symbol:literal, $fact:literal $(,)?) => {
        $crate::Original { symbol: $symbol, fact: $fact }
    };
}

impl fmt::Display for Original {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [original {}]", self.fact, self.symbol)
    }
}
