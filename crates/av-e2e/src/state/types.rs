//! Newtypes and enums shared by the areas, for the raw integers the game's interfaces take and
//! answer. Area-specific ones (ordinance ids, disaster kinds...) live in their area module.

use crate::leaf_diff;

/// The zone grid's value, stored as a signed byte. Values 1..9 are the residential, commercial and industrial zones, tested with the bitmask `1022 >> type`. The numbers match those used when placing zones in scenario scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Zone {
    None,
    ResLow,
    ResMedium,
    ResHigh,
    ComLow,
    ComMedium,
    ComHigh,
    /// 7: agriculture (the low-density industrial slot).
    Agriculture,
    /// 8: medium-density (dirty/manufacturing) industry.
    IndMedium,
    /// 9: high-density (high-tech) industry.
    IndHigh,
    Military,
    Airport,
    Seaport,
    Spaceport,
    Landfill,
    /// 15: a plopped (ploppable) lot's cells.
    Plopped,
    /// Any other grid value (a broken read shows here, never as None).
    Other(i32),
}

impl Zone {
    pub fn from_raw(v: i32) -> Zone {
        use Zone::*;
        match v {
            0 => None,
            1 => ResLow,
            2 => ResMedium,
            3 => ResHigh,
            4 => ComLow,
            5 => ComMedium,
            6 => ComHigh,
            7 => Agriculture,
            8 => IndMedium,
            9 => IndHigh,
            10 => Military,
            11 => Airport,
            12 => Seaport,
            13 => Spaceport,
            14 => Landfill,
            15 => Plopped,
            o => Other(o),
        }
    }

    pub fn raw(self) -> i32 {
        use Zone::*;
        match self {
            None => 0,
            ResLow => 1,
            ResMedium => 2,
            ResHigh => 3,
            ComLow => 4,
            ComMedium => 5,
            ComHigh => 6,
            Agriculture => 7,
            IndMedium => 8,
            IndHigh => 9,
            Military => 10,
            Airport => 11,
            Seaport => 12,
            Spaceport => 13,
            Landfill => 14,
            Plopped => 15,
            Other(o) => o,
        }
    }

    pub fn is_rci(self) -> bool {
        (1..=9).contains(&self.raw())
    }

    pub fn is_residential(self) -> bool {
        matches!(self, Zone::ResLow | Zone::ResMedium | Zone::ResHigh)
    }

    pub fn is_commercial(self) -> bool {
        matches!(self, Zone::ComLow | Zone::ComMedium | Zone::ComHigh)
    }

    pub fn is_industrial(self) -> bool {
        matches!(self, Zone::Agriculture | Zone::IndMedium | Zone::IndHigh)
    }
}

/// The wealth level of a residential or commercial occupant group: 1 low ($), 2 medium ($$), 3 high ($$$). This matches the purpose/wealth numbering used for occupants and demand ids (R$ = 0x1010, R$$ = 0x1020, R$$$ = 0x1030; the wealth is the high nibble of the second byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Wealth {
    Low,
    Medium,
    High,
}

impl Wealth {
    pub const ALL: [Wealth; 3] = [Wealth::Low, Wealth::Medium, Wealth::High];
    pub fn raw(self) -> u32 {
        match self {
            Wealth::Low => 1,
            Wealth::Medium => 2,
            Wealth::High => 3,
        }
    }
}

/// The three tax groups: the index selects the group, 0 residential, 1 commercial, 2 industrial.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaxGroup {
    Residential,
    Commercial,
    Industrial,
}

/// A cell of the city grid (x east, z south), what the managers take as (int, int).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Cell {
    pub x: i32,
    pub z: i32,
}

impl Cell {
    pub fn new(x: i32, z: i32) -> Cell {
        Cell { x, z }
    }
}

leaf_diff!(Zone, Wealth, TaxGroup, Cell);
