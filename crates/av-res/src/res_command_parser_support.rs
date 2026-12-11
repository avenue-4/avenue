//! Module-level constants (`k_zero`, `k_one`, colour and axis constants) are defined once for the whole crate in the shared types module.
//! The parser string constants below are the same in every translation unit that includes them, so they are defined once here as `&str`.
//! The two stop-character sets are built by concatenating the whitespace, bracket and quote sets.

/// Unprocessed switch prefix characters: `-`.
pub const K_UNPROCESSED_SWITCH_CHARS: &str = "-";
/// Characters that introduce a switch: `-` or `+`.
pub const K_SWITCH_CHARS: &str = "-+";
/// Comment marker: `#`.
pub const K_COMMENT: &str = "#";
/// Whitespace characters: space, tab, newline and carriage return.
pub const K_WHITE_SPACE: &str = " \t\n\r";
/// Quote characters: single and double quote.
pub const K_QUOTES: &str = "'\"";
/// Opening bracket characters: `[`, `(`, `{`.
pub const K_OPEN_BRACKETS: &str = "[({";
/// Closing bracket characters: `]`, `)`, `}`.
pub const K_CLOSE_BRACKETS: &str = "])}";
/// Variable-start marker: `$`.
pub const K_VARIABLE_START: &str = "$";

/// Stop characters for parsing: whitespace, opening brackets and quotes.
pub const K_STOP_CHARS_PLUS_QUOTES: &str = " \t\n\r[({'\"";
/// Stop characters: whitespace and opening brackets.
pub const K_STOP_CHARS: &str = " \t\n\r[({";

/// The constants are `const` here, so there is no global initialisation to run; this stays as an empty function so callers can still invoke it.
pub fn global_init() {}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two stop-character sets are the concatenation of the header strings above.
    #[test]
    fn stop_chars_are_the_concatenations() {
        assert_eq!(K_STOP_CHARS_PLUS_QUOTES, [K_WHITE_SPACE, K_OPEN_BRACKETS, K_QUOTES].concat());
        assert_eq!(K_STOP_CHARS, [K_WHITE_SPACE, K_OPEN_BRACKETS].concat());
    }
}
