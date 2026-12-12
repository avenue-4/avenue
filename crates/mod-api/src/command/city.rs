//! The command groups that act on the city as a whole: economy, environment, region, cheats and file export.

use crate::ledger::LedgerTransaction;
use crate::region_job::{REGION_JOB_PAYLOAD_BYTES, check_folder_name};
use crate::sim::TAX_RATE;
use crate::types::{BuildingTypeId, JobKind, Money};
use crate::wire::wire_enum;

/// The fastest simulation speed (the game's third speed button).
pub const MAX_SIM_SPEED: u8 = 3;
/// The longest cheat line, in bytes.
pub const CHEAT_LINE_BYTES: usize = 256;
/// The months of a budget line's year to date.
pub const YEAR_MONTHS: usize = 12;
/// The most bytes of one exported file.
pub const EXPORT_BYTES: usize = 8 << 20;
/// The longest exported file name, in bytes.
pub const EXPORT_NAME_BYTES: usize = 64;

#[derive(Clone, PartialEq, Debug)]
pub enum EconomyCommand {
    /// Adds to the city's funds. Needs `funds`.
    Deposit(Money),
    /// Takes from the city's funds. Needs `funds`.
    Withdraw(Money),
    /// Sets the tax rate of a tax group (`sim::TAX_RESIDENTIAL` / `TAX_COMMERCIAL` / `TAX_INDUSTRIAL`) and wealth
    /// (1..=3), in percent. Needs `sim-write`; the host drops a rate that is not a number and pulls the rest into
    /// [`crate::sim::TAX_RATE`].
    SetTaxRate { zone: u32, wealth: u32, rate: f32 },
    /// Sets a department's funding, in percent of its full funding. Needs `sim-write`; the host pulls the value
    /// into [`crate::sim::FUNDING_PCT`] and the game then caps it at the department's own maximum.
    SetFunding { department: u32, pct: u32 },
    /// Turns an ordinance on or off. Needs `sim-write`; only an ordinance the city has available is turned on.
    SetOrdinance { id: u32, enabled: bool },
    /// Takes a loan, within the game's own bond limits.
    IssueBond { amount: Money },
    /// API 1.1: sets the full (100 % funding) monthly expense of one line item of a department. Needs `sim-write`;
    /// the amount is not negative.
    SetLineItemFullExpenses { department: u32, item: u32, amount: Money },
    /// API 1.1: removes one line item from a department's budget. Needs `sim-write`.
    RemoveLineItem { department: u32, item: u32 },
    /// API 1.1: the mod's own raise of the demand cap of a building type, added to the game's. Needs `sim-write`;
    /// never saved, and cleared when the city closes. Legacy: it always lands on the I-HT Cap demand (`0x4c00`) and
    /// stays for guests built before [`EconomyCommand::SetDemandCapRelief`], which new guests use instead.
    SetTransientCapRelief { building_type: BuildingTypeId, amount: f32 },
    /// API 1.1: the year-to-date values of one budget line, one per month from January, at most
    /// [`YEAR_MONTHS`]. Needs `sim-write`.
    SetYearToDate { line: u32, values: Vec<Money> },
    /// API 1.3: posts a balanced transaction to the mod's own budget line ([`crate::ledger`]). Needs `funds`; the
    /// game applies it once, at the next monthly budget pass, in live play and deterministic runs alike. A
    /// transaction whose entries do not sum to zero is refused with an `Unbalanced` receipt.
    PostLedger { transaction: LedgerTransaction },
    /// API 1.3: the mod's own raise of the supply of the demand `demand` (a demand id of the city's demand
    /// simulator, for example a cap) for the buildings of `building_type`: the demand's supply holds the sum of every
    /// building type's relief. An amount of 0 removes the building type's relief; an amount that is not a number is
    /// refused. Needs `sim-write` and an open city; never saved, and cleared when the city closes. A demand the city
    /// does not have is kept and takes effect while the city has it.
    SetDemandCapRelief { demand: u32, building_type: BuildingTypeId, amount: f32 },
}

#[derive(Clone, PartialEq, Debug)]
pub enum EnvCommand {
    /// `1..=MAX_SIM_SPEED`.
    SetSimSpeed(u8),
    SetPaused(bool),
    /// The visual clock, in hours `0..24`.
    SetTimeOfDay {
        hour: f32,
    },
    /// API 1.1: moves the city's calendar to a date of the Gregorian calendar (`month` 1..=12, `day` within the
    /// month). Live play only.
    SetDate {
        year: u32,
        month: u8,
        day: u8,
    },
    /// API 1.1: runs one day of time passage now, as the clock does at midnight. Live play only.
    StepTimePassage,
}

#[derive(Clone, PartialEq, Debug)]
pub enum CheatCommand {
    /// Registers a cheat code: typing it in the game's cheat box sends `CheatCode` to this mod only. Needs `ui` or
    /// `input`; at most [`crate::ui::MAX_CHEATS`] per mod, removed when the mod goes.
    Register { code: String, help: String },
    /// Runs the line exactly as typing it in the cheat box does, cheats other mods registered included.
    Execute { line: String },
}

#[derive(Clone, PartialEq, Debug)]
pub enum RegionCommand {
    /// Opens the city of the region tile (x, z).
    OpenCity { tile: [u32; 2] },
    /// Redraws the region thumbnail of the open city without a full save.
    RefreshThumbnail,
    /// API 1.3: runs the mod's job of `kind` over a snapshot of the region folder `source` and publishes the files it
    /// hands back as the folder `out` ([`crate::region_job`]). Both are bare folder names of the regions folder;
    /// `out` is never derived by the host. The job kind must be declared; `payload` is at most
    /// [`REGION_JOB_PAYLOAD_BYTES`](crate::region_job::REGION_JOB_PAYLOAD_BYTES).
    SpawnRegionJob { kind: JobKind, source: String, out: String, payload: Vec<u8> },
}

#[derive(Clone, PartialEq, Debug)]
pub enum ExportCommand {
    /// Writes a file of at most [`EXPORT_BYTES`] into the mod's own export folder. `name` is a bare file name
    /// ([`ExportCommand::check`]).
    WriteFile { name: String, bytes: Vec<u8> },
}

wire_enum!(EconomyCommand {
    0 => Deposit(amount),
    1 => Withdraw(amount),
    2 => SetTaxRate { zone, wealth, rate },
    3 => SetFunding { department, pct },
    4 => SetOrdinance { id, enabled },
    5 => IssueBond { amount },
    6 => SetLineItemFullExpenses { department, item, amount },
    7 => RemoveLineItem { department, item },
    8 => SetTransientCapRelief { building_type, amount },
    9 => SetYearToDate { line, values },
    10 => PostLedger { transaction },
    11 => SetDemandCapRelief { demand, building_type, amount },
});
wire_enum!(EnvCommand {
    0 => SetSimSpeed(speed),
    1 => SetPaused(paused),
    2 => SetTimeOfDay { hour },
    3 => SetDate { year, month, day },
    4 => StepTimePassage,
});
wire_enum!(CheatCommand { 0 => Execute { line }, 1 => Register { code, help } });
wire_enum!(RegionCommand { 0 => OpenCity { tile }, 1 => RefreshThumbnail, 2 => SpawnRegionJob { kind, source, out, payload } });
wire_enum!(ExportCommand { 0 => WriteFile { name, bytes } });

impl EconomyCommand {
    /// Whether the host takes the command (it also pulls rates and funding into their ranges).
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            EconomyCommand::SetTaxRate { rate, .. } if !rate.is_finite() => {
                Err(format!("the tax rate {rate} is not a number in {TAX_RATE:?}"))
            }
            EconomyCommand::IssueBond { amount } if amount.0 <= 0 => Err("a bond must be positive".to_owned()),
            EconomyCommand::SetLineItemFullExpenses { amount, .. } if amount.0 < 0 => {
                Err(format!("a line item's expense of {} is negative", amount.0))
            }
            EconomyCommand::SetTransientCapRelief { amount, .. }
            | EconomyCommand::SetDemandCapRelief { amount, .. }
                if !amount.is_finite() =>
            {
                Err(format!("the cap relief {amount} is not a number"))
            }
            EconomyCommand::SetYearToDate { values, .. } if values.len() > YEAR_MONTHS => {
                Err(format!("{} months is more than a year", values.len()))
            }
            EconomyCommand::PostLedger { transaction } => transaction.check(),
            _ => Ok(()),
        }
    }
}

impl RegionCommand {
    /// Whether the host takes the command: a region job names two bare folders and a bounded payload.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            RegionCommand::SpawnRegionJob { source, out, payload, .. } => {
                check_folder_name("source", source)?;
                check_folder_name("target", out)?;
                if payload.len() > REGION_JOB_PAYLOAD_BYTES {
                    return Err(format!(
                        "a region job payload of {} bytes is over the {REGION_JOB_PAYLOAD_BYTES} byte cap",
                        payload.len()
                    ));
                }
                Ok(())
            }
            RegionCommand::OpenCity { .. } | RegionCommand::RefreshThumbnail => Ok(()),
        }
    }
}

impl EnvCommand {
    /// Whether the host takes the command.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            EnvCommand::SetSimSpeed(speed) if !(1..=MAX_SIM_SPEED).contains(speed) => {
                Err(format!("the speed {speed} is not 1..={MAX_SIM_SPEED}"))
            }
            EnvCommand::SetTimeOfDay { hour } if !(0.0..24.0).contains(hour) => {
                Err(format!("the hour {hour} is not in 0..24"))
            }
            EnvCommand::SetDate { year, month, day } => match days_in_month(*year, *month) {
                Some(days) if (1..=days).contains(day) => Ok(()),
                _ => Err(format!("{year}-{month:02}-{day:02} is not a date")),
            },
            _ => Ok(()),
        }
    }
}

/// The days of `month` (1..=12) of `year` in the Gregorian calendar; `None` for no such month.
const fn days_in_month(year: u32, month: u8) -> Option<u8> {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    Some(match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    })
}

impl CheatCommand {
    /// Whether the host takes the command: one non-empty line of at most [`CHEAT_LINE_BYTES`].
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            CheatCommand::Execute { line } => {
                if line.trim().is_empty() || line.len() > CHEAT_LINE_BYTES || line.chars().any(char::is_control) {
                    return Err(format!("a cheat line is one line of 1..={CHEAT_LINE_BYTES} bytes"));
                }
                Ok(())
            }
            CheatCommand::Register { code, help } => crate::ui::check_cheat(code, help),
        }
    }
}

/// Names Windows keeps for devices, with or without an extension.
const RESERVED_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2",
    "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

impl ExportCommand {
    /// Whether the host takes the file: at most [`EXPORT_BYTES`], and a name that is safe on every system (1..=64
    /// ASCII letters, digits, `_`, `-` and `.`, not starting or ending with a dot, not a device name).
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        let ExportCommand::WriteFile { name, bytes } = self;
        let plain = name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
        let stem = name.split('.').next().unwrap_or_default();
        if name.is_empty()
            || name.len() > EXPORT_NAME_BYTES
            || !plain
            || name.starts_with('.')
            || name.ends_with('.')
            || RESERVED_NAMES.iter().any(|reserved| stem.eq_ignore_ascii_case(reserved))
        {
            return Err(format!("\"{}\" is not a safe file name", crate::ui::fit_text(name)));
        }
        if bytes.len() > EXPORT_BYTES {
            return Err(format!("a file of {} bytes is over the {EXPORT_BYTES} byte cap", bytes.len()));
        }
        Ok(())
    }
}
