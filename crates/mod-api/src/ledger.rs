//! API 1.3: the balanced ledger a mod moves money through for its own taxes and fees
//! ([`crate::EconomyCommand::PostLedger`]).
//!
//! A transaction is a set of entries on accounts whose amounts sum to exactly zero: one entry on the city's funds,
//! the others on accounts the mod names (the households a levy is taken from, the plant a fee is paid to). The host
//! queues it when the command arrives and applies it once, at the next monthly budget pass: the city's entry is
//! income when it is positive and expense otherwise. The city's side of every transaction is added up per mod and
//! line for the year ([`LedgerLine`]), answered by [`crate::Query::LedgerLines`] and kept in the city's save.

use crate::wire::{wire_enum, wire_struct};

/// The longest account name and line key, in bytes.
pub const LEDGER_NAME_BYTES: usize = 32;
/// The fewest entries of a transaction.
pub const MIN_LEDGER_ENTRIES: usize = 2;
/// The most entries of a transaction.
pub const MAX_LEDGER_ENTRIES: usize = 8;
/// The largest amount of one entry, either sign.
pub const MAX_LEDGER_AMOUNT: i64 = 1_000_000_000;
/// The refusal text of a transaction whose entries do not sum to zero; it comes back as an
/// [`crate::ReceiptReason::Unbalanced`] receipt.
pub const UNBALANCED: &str = "the ledger transaction does not balance";

/// One side of a transaction.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LedgerAccount {
    /// The city's funds: the one account whose entry the game applies.
    CityFunds,
    /// An account the mod names: 1..=[`LEDGER_NAME_BYTES`] bytes of `a-z`, `0-9`, `_` and `.`.
    Mod { name: String },
}

/// One entry: `amount` credited to `account` (negative: debited).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LedgerEntry {
    pub account: LedgerAccount,
    pub amount: i64,
}

/// A transaction posted to the budget line `line` of the posting mod.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LedgerTransaction {
    /// The mod's own line key (as [`LedgerAccount::Mod`] names are spelled); lines of different mods never mix.
    pub line: String,
    /// [`MIN_LEDGER_ENTRIES`]..=[`MAX_LEDGER_ENTRIES`] entries.
    pub entries: Vec<LedgerEntry>,
}

/// One line of the ledger as the city keeps it: the city's side of every transaction `owner` posted to `line` this
/// year (income positive, expense negative).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LedgerLine {
    pub owner: String,
    pub line: String,
    pub year_to_date: i64,
}

wire_enum!(LedgerAccount { 0 => CityFunds, 1 => Mod { name } });
wire_struct!(LedgerEntry { account, amount });
wire_struct!(LedgerTransaction { line, entries });
wire_struct!(LedgerLine { owner, line, year_to_date });

/// Whether `name` is a valid line key or account name.
fn is_ledger_name(name: &str) -> bool {
    (1..=LEDGER_NAME_BYTES).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.'))
}

impl LedgerTransaction {
    /// Whether the host takes the transaction: a valid line key, [`MIN_LEDGER_ENTRIES`]..=[`MAX_LEDGER_ENTRIES`]
    /// entries, each amount within [`MAX_LEDGER_AMOUNT`], exactly one entry on the city's funds, no account twice,
    /// valid account names, and amounts that sum to exactly zero without overflow.
    ///
    /// # Errors
    /// Why it is refused; [`UNBALANCED`] when only the sum is wrong.
    pub fn check(&self) -> Result<(), String> {
        if !is_ledger_name(&self.line) {
            return Err(format!("\"{}\" is not a ledger line key", crate::ui::fit_text(&self.line)));
        }
        let count = self.entries.len();
        if !(MIN_LEDGER_ENTRIES..=MAX_LEDGER_ENTRIES).contains(&count) {
            return Err(format!(
                "a ledger transaction has {MIN_LEDGER_ENTRIES} to {MAX_LEDGER_ENTRIES} entries, not {count}"
            ));
        }
        let mut city = 0usize;
        for (at, entry) in self.entries.iter().enumerate() {
            if entry.amount.unsigned_abs() > MAX_LEDGER_AMOUNT.unsigned_abs() {
                return Err(format!("the ledger amount {} is over {MAX_LEDGER_AMOUNT}", entry.amount));
            }
            match &entry.account {
                LedgerAccount::CityFunds => city += 1,
                LedgerAccount::Mod { name } if !is_ledger_name(name) => {
                    return Err(format!("\"{}\" is not a ledger account name", crate::ui::fit_text(name)));
                }
                LedgerAccount::Mod { .. } => {}
            }
            if self.entries[..at].iter().any(|earlier| earlier.account == entry.account) {
                return Err("a ledger transaction names an account twice".to_owned());
            }
        }
        if city != 1 {
            return Err(format!("a ledger transaction has exactly one city funds entry, not {city}"));
        }
        let sum = self.entries.iter().try_fold(0i64, |sum, entry| sum.checked_add(entry.amount));
        if sum != Some(0) {
            return Err(UNBALANCED.to_owned());
        }
        Ok(())
    }

    /// The city's side of the transaction: the amount of its [`LedgerAccount::CityFunds`] entry (0 for a
    /// transaction without one, which [`Self::check`] refuses).
    #[must_use]
    pub fn city_amount(&self) -> i64 {
        self.entries.iter().find(|entry| entry.account == LedgerAccount::CityFunds).map_or(0, |entry| entry.amount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{from_bytes, to_bytes};

    fn household(amount: i64) -> LedgerEntry {
        LedgerEntry { account: LedgerAccount::Mod { name: "households".to_owned() }, amount }
    }

    fn city(amount: i64) -> LedgerEntry {
        LedgerEntry { account: LedgerAccount::CityFunds, amount }
    }

    fn levy(entries: Vec<LedgerEntry>) -> LedgerTransaction {
        LedgerTransaction { line: "housing_levy".to_owned(), entries }
    }

    /// Behaviour: a levy of 1200 from the households to the city passes, and its city side is +1200.
    #[test]
    fn a_balanced_levy_passes() {
        let tx = levy(vec![city(1200), household(-1200)]);
        assert_eq!(tx.check(), Ok(()));
        assert_eq!(tx.city_amount(), 1200);
    }

    /// Behaviour: entries that do not sum to zero are refused with exactly [`UNBALANCED`]; four entries that cancel
    /// out pass. Why: the receipt reason `Unbalanced` is derived from this text.
    #[test]
    fn an_unbalanced_sum_is_refused() {
        assert_eq!(levy(vec![city(1200), household(-1000)]).check(), Err(UNBALANCED.to_owned()));
        let named = |name: &str, amount| LedgerEntry { account: LedgerAccount::Mod { name: name.to_owned() }, amount };
        let near = levy(vec![city(1), named("a", -1), named("b", 1), named("c", -1)]);
        assert_eq!(near.check(), Ok(()));
        assert_eq!(levy(vec![city(1), named("a", -2)]).check(), Err(UNBALANCED.to_owned()));
    }

    /// Behaviour: no city entry, two city entries, a duplicate account, an amount past 1e9, too few or too many
    /// entries and badly spelled names are refused, each with its own reason (not `UNBALANCED`).
    #[test]
    fn malformed_transactions_are_refused() {
        let refused = |tx: LedgerTransaction| {
            let why = tx.check().expect_err("refused");
            assert_ne!(why, UNBALANCED, "{tx:?}");
        };
        refused(levy(vec![household(5), LedgerEntry { account: LedgerAccount::Mod { name: "b".into() }, amount: -5 }]));
        refused(levy(vec![city(5), city(-5)]));
        refused(levy(vec![city(10), household(-5), household(-5)]));
        refused(levy(vec![city(MAX_LEDGER_AMOUNT + 1), household(-MAX_LEDGER_AMOUNT - 1)]));
        refused(levy(vec![city(i64::MIN), household(i64::MAX)]));
        refused(levy(vec![city(0)]));
        let many: Vec<LedgerEntry> = std::iter::once(city(0))
            .chain((0..8).map(|i| LedgerEntry { account: LedgerAccount::Mod { name: format!("a{i}") }, amount: 0 }))
            .collect();
        refused(levy(many));
        refused(LedgerTransaction { line: "Housing".to_owned(), entries: vec![city(1), household(-1)] });
        refused(LedgerTransaction { line: "x".repeat(33), entries: vec![city(1), household(-1)] });
        refused(levy(vec![city(1), LedgerEntry { account: LedgerAccount::Mod { name: String::new() }, amount: -1 }]));
        assert_eq!(levy(vec![city(MAX_LEDGER_AMOUNT), household(-MAX_LEDGER_AMOUNT)]).check(), Ok(()));
    }

    /// Behaviour: a transaction encodes as the line, the entry count and each entry's account tag (0 = city, 1 =
    /// named, then the name) and little-endian amount, and decodes back.
    /// Why: the layout is frozen once shipped.
    #[test]
    fn the_transaction_layout_is_pinned() {
        let tx = LedgerTransaction { line: "l".to_owned(), entries: vec![city(2), household(-2)] };
        let bytes = to_bytes(&tx);
        let mut expected = vec![1, 0, 0, 0, b'l', 2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 1, 10, 0, 0, 0];
        expected.extend_from_slice(b"households");
        expected.extend_from_slice(&(-2i64).to_le_bytes());
        assert_eq!(bytes, expected);
        assert_eq!(from_bytes::<LedgerTransaction>(&bytes), Ok(tx));
        let line = LedgerLine { owner: "m".to_owned(), line: "l".to_owned(), year_to_date: -3 };
        assert_eq!(from_bytes::<LedgerLine>(&to_bytes(&line)), Ok(line));
    }
}
