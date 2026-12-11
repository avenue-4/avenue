//! The simulator and the city object itself: SimulatorInterface (speed, date, pause) and CityInterface
//! (established flag, names, size).

use super::{City, R};
use crate::{leaf_diff, snapshot};

/// A simulator date. Ordered by calendar position (field order year, month, day, day number; `day_number` is monotonic).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SimDate {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    /// days since the calendar's epoch, monotonic.
    pub day_number: i64,
}

impl SimDate {
    /// Months since year 0 (for "n months later").
    pub fn month_index(&self) -> i64 {
        self.year * 12 + self.month
    }
}

/// Simulation speed, accepted only as 0 to 2. The ambience filters for slow, medium and fast test for 0, 1 and 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SimSpeed {
    /// 0 (the "Llama" speed button).
    Slow,
    /// 1 ("Cheetah").
    Medium,
    /// 2 ("African Elephant"); the speed the game starts a city at (SetSimSpeed(2), determinism.rs).
    Fast,
    /// Any other raw value (never expected).
    Other(i32),
}

impl SimSpeed {
    pub fn from_raw(v: i32) -> SimSpeed {
        match v {
            0 => SimSpeed::Slow,
            1 => SimSpeed::Medium,
            2 => SimSpeed::Fast,
            o => SimSpeed::Other(o),
        }
    }

    pub fn raw(self) -> i32 {
        match self {
            SimSpeed::Slow => 0,
            SimSpeed::Medium => 1,
            SimSpeed::Fast => 2,
            SimSpeed::Other(o) => o,
        }
    }
}

leaf_diff!(SimDate, SimSpeed);

snapshot! {
    /// The simulator clock and the city's identity.
    pub struct SimState {
        /// Whether the city has been established.
        pub established: bool,
        /// The city grid size in cells along x, as the dump's `city size` record prints.
        pub size_x: u32,
        /// Same, z.
        pub size_z: u32,
        /// Raw city size type, as the dump's `type=` field.
        pub size_type: i32,
        pub city_name: String,
        pub mayor_name: String,
        pub date: SimDate,
        pub speed: SimSpeed,
        /// Whether the player has paused the simulation.
        pub paused: bool,
    }
}

impl City {
    fn simulator(&self) -> R<std::rc::Rc<dyn av_iface::SimulatorInterface>> {
        self.get("simulator", |c| c.get_simulator())
    }

    /// Whether the city is founded, i.e. past the "Found city" step.
    pub fn established(&self) -> R<bool> {
        Ok(self.raw()?.get_established())
    }

    /// The city grid size in cells, `(x, z)`, as the dump's `city size WxH` record prints.
    pub fn size_cells(&self) -> R<(u32, u32)> {
        let c = self.raw()?;
        Ok((c.cell_count_x() as u32, c.cell_count_z() as u32))
    }

    /// Raw city size type: small, medium or large city tile.
    pub fn size_type(&self) -> R<i32> {
        Ok(self.raw()?.get_city_size_type())
    }

    pub fn name(&self) -> R<String> {
        let mut s = av_iface::EngineString::new();
        self.raw()?.get_city_name(&mut s);
        Ok(s.as_str().to_string())
    }

    pub fn mayor_name(&self) -> R<String> {
        let mut s = av_iface::EngineString::new();
        self.raw()?.get_mayor_name(&mut s);
        Ok(s.as_str().to_string())
    }

    /// Empty for a city that has never been saved.
    pub fn save_file_path(&self) -> R<String> {
        let mut s = av_iface::EngineString::new();
        self.raw()?.get_city_save_file_path(&mut s);
        Ok(s.as_str().to_string())
    }

    pub fn date(&self) -> R<SimDate> {
        let d = self.simulator()?.get_sim_date().ok_or("the simulator has no date")?;
        Ok(SimDate {
            year: d.year() as i64,
            month: d.month() as i64,
            day: d.day_of_month() as i64,
            day_number: d.day_number() as i64,
        })
    }

    pub fn speed(&self) -> R<SimSpeed> {
        Ok(SimSpeed::from_raw(self.simulator()?.get_sim_speed()))
    }

    /// Whether the player has paused the simulation. Hidden and emergency pauses are not included.
    pub fn paused(&self) -> R<bool> {
        Ok(self.simulator()?.is_paused())
    }

    /// The simulator clock and the city identity in one snapshot.
    pub fn sim(&self) -> R<SimState> {
        Ok(SimState {
            established: self.established()?,
            size_x: self.size_cells()?.0,
            size_z: self.size_cells()?.1,
            size_type: self.size_type()?,
            city_name: self.name()?,
            mayor_name: self.mayor_name()?,
            date: self.date()?,
            speed: self.speed()?,
            paused: self.paused()?,
        })
    }
}
