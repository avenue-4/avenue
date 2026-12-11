//! The health and education advisor. Embeds `AdvisorBase`, as the other derived advisors do. The base's update and simulate hooks are its virtual calls.
//! Differences from the original game:
//! - Advice subjects are created by [`new_advice_subject`], since the framework has no global component lookup yet.
//!   By default it builds the crate's `AdviceSubject`; [`set_advice_subject_factory`] swaps it.
//! - The occupant list is a `Vec`, walked from the end with `pop()`.
//! - Query data, percentage values and local coordinates start at zero rather than uninitialised.
//!   They are only read if the simulator does not write them.

use av_api::msg::{self, match_msg};
use av_api::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_api::*;
use framework::message2::{MessageRef, MessageTarget2Interface};

use crate::advice_subject::AdviceSubject;
use crate::advisor::{AdvisorBase, OCCUPANT_TYPE_BUILDING};
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

/// Index of each group vector in [`with_group_vector`].
pub const K_ELEMENTARY_SCHOOLS_GROUP_VECTOR: usize = 0;
pub const K_HIGH_SCHOOLS_GROUP_VECTOR: usize = 1;
pub const K_COLLEGES_GROUP_VECTOR: usize = 2;
pub const K_ALL_SCHOOLS_GROUP_VECTOR: usize = 3;
pub const K_ALL_EDUCATIONAL_GROUP_VECTOR: usize = 4;
pub const K_MUSEUMS_GROUP_VECTOR: usize = 5;
pub const K_LIBRARIES_GROUP_VECTOR: usize = 6;
pub const K_HOSPITALS_GROUP_VECTOR: usize = 7;
pub const K_CLINICS_GROUP_VECTOR: usize = 8;
pub const K_ALL_HEALTH_GROUP_VECTOR: usize = 9;

/// Access to one of the group vectors (`kElementarySchoolsGroupVector`...).
pub fn with_group_vector<R>(which: usize, f: impl FnOnce(&mut Vec<u32>) -> R) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.group_vectors.borrow_mut()[which]))
}

/// Initialises the shared header constants, then the ten group vectors, which start empty. The vectors are thread-local, so this restores that empty state.
pub fn global_init() {
    THREAD_STATE.with(|tls| *tls.group_vectors.borrow_mut() = Default::default());
}

// ---------------------------------------------------------------------------------------------
// R3-O2-02: AdvisorHQ

/// The class identifier of this advisor.
pub const CLSID_ADVISOR_HQ: u32 = 0x6a5f_8755;
/// Class ID of the advice subject created during variable updates.
pub const CLSID_ADVICE_SUBJECT_HQ: u32 = 0x6a26_d049;
pub const IID_ADVICE_SUBJECT_HQ: u32 = 0x6a26_d050;
/// Department IDs used for budget lookups in `update_variables`: health and education.
pub const DEPARTMENT_HEALTH: u32 = 0x0918_8f42;
pub const DEPARTMENT_EDUCATION: u32 = 0x0918_8f4c;

/// Group ID arrays for the advisor's building groups, each loaded into its vector by a range insert.
/// The colleges range ends early, the all-educational range ends at a later point, and the all-health range at the end of its array.
pub const K_ELEMENTARY_SCHOOLS_GROUP_ARRAY: [u32; 1] = [0x150f];
pub const K_HIGH_SCHOOLS_GROUP_ARRAY: [u32; 1] = [0x1510];
pub const K_COLLEGES_GROUP_ARRAY: [u32; 1] = [0x1504];
pub const K_ALL_EDUCATIONAL_GROUP_ARRAY: [u32; 6] = [0x150f, 0x1510, 0x1514, 0x1504, 0x1506, 0x1505];
pub const K_ALL_SCHOOLS_GROUP_ARRAY: [u32; 4] = [0x150f, 0x1510, 0x1514, 0x1504];
pub const K_MUSEUMS_GROUP_ARRAY: [u32; 1] = [0x1506];
pub const K_LIBRARIES_GROUP_ARRAY: [u32; 1] = [0x1505];
pub const K_HOSPITALS_GROUP_ARRAY: [u32; 1] = [0x1513];
pub const K_CLINICS_GROUP_ARRAY: [u32; 1] = [0x1512];
pub const K_ALL_HEALTH_GROUP_ARRAY: [u32; 2] = [0x1513, 0x1512];

type SubjectFactory = Rc<dyn Fn() -> Option<Rc<dyn AdviceSubjectInterface>>>;

thread_local! {
    static SUBJECT_FACTORY: RefCell<Option<SubjectFactory>> = const { RefCell::new(None) };
}

/// Replaces the `GetClassObject(AdviceSubject)` (None goes back to the crate's `AdviceSubject`).
pub fn set_advice_subject_factory(f: Option<SubjectFactory>) {
    SUBJECT_FACTORY.with(|s| *s.borrow_mut() = f);
}

/// `COM()->GetClassObject(0x6a26d049, 0x6a26d050, &p)`. The original does not test the result.
pub fn new_advice_subject() -> Rc<dyn AdviceSubjectInterface> {
    let f = SUBJECT_FACTORY.with(|s| s.borrow().clone());
    match f {
        Some(f) => f().expect("GetClassObject(cSC4AdviceSubject) failed: the original crashes"),
        None => AdviceSubject::new(),
    }
}

/// The subject of an occupant: a new `AdviceSubject` is made around the handle from
/// `av_iface::occupant_handle`.
/// Null occupant: no subject (the original passes the null pointer).
fn occupant_subject(occ: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn AdviceSubjectInterface>> {
    let occ = occ?;
    let unk = av_iface::occupant_handle(occ.clone());
    let subj = new_advice_subject();
    subj.set_object(Some(&unk));
    Some(subj)
}

/// Creates the advice subject for a cell, placing it at the cell's x and z coordinates, converted from unsigned integers to floats.
fn cell_subject(x: u32, z: u32) -> Rc<dyn AdviceSubjectInterface> {
    let subj = new_advice_subject();
    subj.set_location(x.to_f32_lossy(), z.to_f32_lossy());
    subj
}

fn new_query_data() -> ResidentialSimulatorQueryData {
    ResidentialSimulatorQueryData {
        name: framework::string::EngineString::new(),
        f20: 0,
        property_a_28: 0,
        property_b_2c: 0,
        tract_quotient_30: 0,
        tract_ceil_quotient_34: 0,
        property_c_38: 0,
        float_property_3c: 0.0,
        budget_factor_40: 0.0,
        budget_value_44: 0,
        budget_factor_48: 0.0,
        budget_value_4c: 0,
    }
}

/// What changes between the five sweeps of `update_occupant_variables`.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Looks up the hospital buildings, with funding set to `false`, and then the hospital query
    /// data.
    Health,
    /// Looks up the school buildings, with funding set to `true`, and then the school query data.
    Education,
}

/// The advisor, built on `AdvisorBase`, plus the `group_vectors_built` flag.
pub struct AdvisorHQ {
    me: Weak<Self>,
    pub base: AdvisorBase,
    /// Set once the assembled group vectors are built; managed by Init and Shutdown.
    pub group_vectors_built: Cell<bool>,
}

impl AdvisorHQ {
    /// The constructor, inlined into the factory: runs the base's constructor and clears
    /// `group_vectors_built`.
    /// Registers itself as the host of the base.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self {
            me: me.clone(),
            base: AdvisorBase::new(),
            group_vectors_built: Cell::new(false),
        })
    }

    /// Destructor: releases this advisor's state, then the base advisor's.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    /// The class identifier of this advisor.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_ADVISOR_HQ
    }

    /// One sweep over a building group. Releases the previous occupant list and records the group's building count as a float.
    /// Walking the list from last to first, it tracks the lowest funding percentage and the lowest grade (grade × 100) with their occupants. Each occupant is released and removed from the list.
    /// Finally it stores the lowest funding (× 100) and lowest grade as local values, each tied to its occupant's subject, or to nothing if there was no occupant. Returns the list size as a float.
    #[allow(clippy::too_many_arguments)]
    fn scan(
        om: &dyn OccupantManagerInterface,
        rs: &dyn ResidentialSimulatorInterface,
        sys: &dyn AdvisorSystemInterface,
        list: &mut Vec<Rc<dyn OccupantInterface>>,
        qd: &mut ResidentialSimulatorQueryData,
        pct: &mut (Percentage, Percentage),
        kind: Kind,
        group: usize,
        names: [&str; 3],
    ) -> (usize, f32) {
        let groups = with_group_vector(group, |v| v.clone());
        om.release_occupant_list(list);
        match kind {
            Kind::Health => rs.get_hospital_buildings(list, Some(&groups)),
            Kind::Education => rs.get_school_buildings(list, Some(&groups)),
        }
        let n = list.len();
        let nf = n.to_f32_lossy();
        sys.set_global_value(names[0], f64::from(nf));
        let mut min_funding = f32::MAX;
        let mut min_grade = f32::MAX;
        let mut worst_funding: Option<Rc<dyn OccupantInterface>> = None;
        let mut worst_grade: Option<Rc<dyn OccupantInterface>> = None;
        if n != 0 {
            while let Some(occ) = list.last().cloned() {
                rs.get_occupant_funding_percentages(Some(&occ), &mut pct.0, &mut pct.1, kind == Kind::Education);
                let f = pct.0.0;
                if min_funding > f {
                    min_funding = f;
                    worst_funding = Some(occ.clone());
                }
                match kind {
                    Kind::Health => rs.get_hospital_query_data(Some(&occ), qd),
                    Kind::Education => rs.get_school_query_data(Some(&occ), qd),
                };
                let g = qd.float_property_3c * 100.0f32;
                if min_grade > g {
                    worst_grade = Some(occ.clone());
                }
                list.pop();
                drop(occ);
                min_grade = if g < min_grade { g } else { min_grade };
            }
        }
        let subj = occupant_subject(worst_funding.as_ref());
        sys.set_local_value(names[1], f64::from(min_funding * 100.0f32), subj.as_ref());
        drop(subj);
        let subj = occupant_subject(worst_grade.as_ref());
        sys.set_local_value(names[2], f64::from(min_grade), subj.as_ref());
        (n, nf)
    }

    /// Refreshes the occupant-based variables: five sweeps (hospitals, clinics, schools, museums, libraries; see `scan`), the totals for each system, and the final counts per group. Calculations are done in float and converted to double when passed on.
    pub fn update_occupant_variables(&self) {
        let om = ctx().occupant_manager();
        let sys = ctx().advisor_system();
        let rs = ctx().residential_sim();
        let mut qd = new_query_data();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let mut pct = (Percentage(0.0), Percentage(0.0));

        let (_, hosp) = Self::scan(
            &*om,
            &*rs,
            &*sys,
            &mut list,
            &mut qd,
            &mut pct,
            Kind::Health,
            K_HOSPITALS_GROUP_VECTOR,
            ["g_num_hospitals", "l_hospital_funding_l", "l_hospital_grade_l"],
        );
        let (_, clin) = Self::scan(
            &*om,
            &*rs,
            &*sys,
            &mut list,
            &mut qd,
            &mut pct,
            Kind::Health,
            K_CLINICS_GROUP_VECTOR,
            ["g_num_clinics", "l_clinic_funding_l", "l_clinic_grade_l"],
        );
        // Hospital system totals over all health buildings. Coverage is the `f38` figure divided by population plus one, times 100.
        let all_health = with_group_vector(K_ALL_HEALTH_GROUP_VECTOR, |v| v.clone());
        rs.get_hospital_system_totals(&mut qd, &all_health);
        let served = qd.property_c_38;
        let pop = rs.get_population();
        sys.set_global_value(
            "g_health_coverage_p",
            f64::from(served.to_f32_lossy() / (pop.to_f32_lossy() + 1.0f32) * 100.0f32),
        );
        // Average grade over hospitals and clinics combined, computed only when the sum is positive.
        let sum = hosp + clin;
        let grade = if sum > 0.0 { qd.float_property_3c * 100.0f32 / sum } else { 0.0 };
        sys.set_global_value("ga_health_grade", f64::from(grade));

        let all_schools = with_group_vector(K_ALL_SCHOOLS_GROUP_VECTOR, |v| v.clone());
        let (n, nf) = Self::scan(
            &*om,
            &*rs,
            &*sys,
            &mut list,
            &mut qd,
            &mut pct,
            Kind::Education,
            K_ALL_SCHOOLS_GROUP_VECTOR,
            ["g_num_schools", "l_school_funding_l", "l_school_grade_l"],
        );
        rs.get_school_system_totals(&mut qd, &all_schools);
        let grade = if n == 0 { 0.0 } else { qd.float_property_3c * 100.0f32 / nf };
        sys.set_global_value("ga_school_grade", f64::from(grade));

        for (group, names, served_name, avg_name) in [
            (
                K_MUSEUMS_GROUP_VECTOR,
                ["g_num_museums", "l_museum_funding_l", "l_museum_grade_l"],
                "g_num_museum_served",
                "ga_museum_grade",
            ),
            (
                K_LIBRARIES_GROUP_VECTOR,
                ["g_num_libraries", "l_library_funding_l", "l_library_grade_l"],
                "g_num_library_served",
                "ga_library_grade",
            ),
        ] {
            let (n, nf) = Self::scan(&*om, &*rs, &*sys, &mut list, &mut qd, &mut pct, Kind::Education, group, names);
            let v = with_group_vector(group, |v| v.clone());
            rs.get_school_system_totals(&mut qd, &v);
            // Stores the served figure as a double.
            sys.set_global_value(served_name, f64::from(qd.property_c_38));
            let grade = if n == 0 { 0.0 } else { qd.float_property_3c * 100.0f32 / nf };
            sys.set_global_value(avg_name, f64::from(grade));
        }

        // Recomputes school system totals over all schools for the education coverage figure.
        rs.get_school_system_totals(&mut qd, &all_schools);
        let served = qd.property_c_38;
        let pop = rs.get_population();
        sys.set_global_value(
            "g_education_coverage_p",
            f64::from(served.to_f32_lossy() / (pop.to_f32_lossy() + 1.0f32) * 100.0f32),
        );

        // Records only the building count for each group, releasing the occupant list before each count. Counts are stored as doubles.
        for (group, name) in [
            (K_ALL_SCHOOLS_GROUP_VECTOR, "g_num_educational_buildings"),
            (K_ELEMENTARY_SCHOOLS_GROUP_VECTOR, "g_num_elem_schools"),
            (K_HIGH_SCHOOLS_GROUP_VECTOR, "g_num_high_schools"),
            (K_COLLEGES_GROUP_VECTOR, "g_num_colleges"),
        ] {
            om.release_occupant_list(&mut list);
            let v = with_group_vector(group, |v| v.clone());
            rs.get_school_buildings(&mut list, Some(&v));
            sys.set_global_value(name, (list.len() as u64).to_f64_lossy());
        }
        om.release_occupant_list(&mut list);
    }

    /// Refreshes the advisor's variables: health and education funding (department budget, funding percentage × 100), global averages (the LE value taken from its low byte), and the HQ and EQ extremes by cell, each given a new location subject. Then runs `update_occupant_variables`.
    /// The bool from the min/max cell coordinate lookup is ignored. The `l_tract_life_exp_*` variables repeat the HQ data.
    pub fn update_variables(&self) {
        let sys = ctx().advisor_system();
        let rs = ctx().residential_sim();
        let budget = ctx().budget_sim();
        let dept =
            budget.get_department_budget(DEPARTMENT_HEALTH).expect("GetDepartmentBudget null: the original crashes");
        sys.set_global_value("g_health_funding_p", f64::from(dept.get_funding_percentage().0 * 100.0f32));
        sys.set_global_value("ga_life_exp", f64::from(rs.get_global_le().trunc::<u8>()));
        sys.set_global_value("ga_health", f64::from(rs.get_global_hq()));
        sys.set_global_value("ga_education", f64::from(rs.get_global_eq()));

        let (mut x0, mut z0, mut x1, mut z1, mut lo, mut hi) = (0u32, 0u32, 0u32, 0u32, 0f32, 0f32);
        rs.get_hq_min_and_max_cell_coords(&mut x0, &mut z0, &mut x1, &mut z1, &mut lo, &mut hi);
        for (name, x, z, v) in [
            ("l_tract_life_exp_l", x0, z0, lo),
            ("l_tract_hq_l", x0, z0, lo),
            ("l_tract_life_exp_h", x1, z1, hi),
            ("l_tract_hq_h", x1, z1, hi),
        ] {
            let subj = cell_subject(x, z);
            sys.set_local_value(name, f64::from(v), Some(&subj));
        }
        sys.set_global_value("g_num_treated_patients", 0.0);
        sys.set_global_value("g_health_capacity", 0.0);

        let dept =
            budget.get_department_budget(DEPARTMENT_EDUCATION).expect("GetDepartmentBudget null: the original crashes");
        sys.set_global_value("g_education_funding_p", f64::from(dept.get_funding_percentage().0 * 100.0f32));
        rs.get_eq_min_and_max_cell_coords(&mut x0, &mut z0, &mut x1, &mut z1, &mut lo, &mut hi);
        for (name, x, z, v) in [("l_tract_eq_l", x0, z0, lo), ("l_tract_eq_h", x1, z1, hi)] {
            let subj = cell_subject(x, z);
            sys.set_local_value(name, f64::from(v), Some(&subj));
        }
        self.update_occupant_variables();
    }

    /// Handles messages. For the first two building messages, the building's type is read, the state word is cleared, a self-update is posted, and bit 0 of the state word is set.
    /// For the third message, if bit 0 is set, refreshes the occupant variables and clears the state word.
    /// The first two cases call the base handler and return true. Other messages go only to the base handler.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        // `type - 0x99ef1142 < 2` (unsigned): the two occupant messages
        match_msg!(msg {
            msg::OccupantInserted(m) => self.on_building_changed(m.occupant),
            msg::OccupantRemoved(m) => self.on_building_changed(m.occupant),
            msg::AdvisorSelfUpdate(_) => {
                if self.base.value_144.get() & 1 != 0 {
                    self.update_occupant_variables();
                }
                self.base.value_144.set(0);
            }
            _ => return self.base.do_message(self, msg),
        });
        self.base.do_message(self, msg);
        true
    }

    /// Handles the message cases 0x99ef1142 and 0x99ef1143: reads the occupant with no null test. A
    /// building (type 0x278128a0, `OCCUPANT_TYPE_BUILDING`) posts the self-update when none is
    /// pending, and sets the low bit of the advisor's state word.
    fn on_building_changed(&self, occupant: Option<Rc<dyn OccupantInterface>>) {
        let occ = occupant.expect("GetVoid1 null: the original crashes");
        if occ.get_type() == OCCUPANT_TYPE_BUILDING {
            if self.base.value_144.get() == 0 {
                self.base.post_self_update(self, 0, 0);
            }
            self.base.value_144.set(self.base.value_144.get() | 1);
        }
    }

    /// Initialises the base advisor; returns false if that fails. Otherwise sets the initialised flag. On the first init, fills the ten group vectors from their arrays in declaration order, by appending each range.
    pub fn init(&self, index: i32) -> bool {
        if !self.base.init(self, index) {
            return false;
        }
        self.base.update_variables_pending.set(true);
        if self.group_vectors_built.get() {
            return true;
        }
        self.group_vectors_built.set(true);
        let arrays: [(usize, &[u32]); 10] = [
            (K_ELEMENTARY_SCHOOLS_GROUP_VECTOR, &K_ELEMENTARY_SCHOOLS_GROUP_ARRAY),
            (K_HIGH_SCHOOLS_GROUP_VECTOR, &K_HIGH_SCHOOLS_GROUP_ARRAY),
            (K_COLLEGES_GROUP_VECTOR, &K_COLLEGES_GROUP_ARRAY),
            (K_ALL_EDUCATIONAL_GROUP_VECTOR, &K_ALL_EDUCATIONAL_GROUP_ARRAY),
            (K_ALL_SCHOOLS_GROUP_VECTOR, &K_ALL_SCHOOLS_GROUP_ARRAY),
            (K_MUSEUMS_GROUP_VECTOR, &K_MUSEUMS_GROUP_ARRAY),
            (K_LIBRARIES_GROUP_VECTOR, &K_LIBRARIES_GROUP_ARRAY),
            (K_HOSPITALS_GROUP_VECTOR, &K_HOSPITALS_GROUP_ARRAY),
            (K_CLINICS_GROUP_VECTOR, &K_CLINICS_GROUP_ARRAY),
            (K_ALL_HEALTH_GROUP_VECTOR, &K_ALL_HEALTH_GROUP_ARRAY),
        ];
        for (which, a) in arrays {
            with_group_vector(which, |v| v.extend_from_slice(a));
        }
        true
    }

    /// If the vectors were filled, clears the flag and empties the ten group vectors. Then shuts down the base advisor.
    pub fn shutdown(&self) -> bool {
        if self.group_vectors_built.get() {
            self.group_vectors_built.set(false);
            for which in 0..10 {
                with_group_vector(which, std::vec::Vec::clear);
            }
        }
        self.base.shutdown(self)
    }
}

impl MessageTarget2Interface for AdvisorHQ {
    /// Forwards the message to the advisor's message handler.
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorHQ::do_message(self, msg)
    }
}

impl crate::advisor::AdvisorClass for AdvisorHQ {
    /// Daily simulation step, delegated to the base advisor.
    fn simulate_day(&self) {
        self.base.simulate_day(self);
    }
    /// Monthly simulation step, delegated to the base advisor.
    fn simulate_month(&self) {
        self.base.simulate_month(self);
    }
    /// Variable refresh hook, implemented by `update_variables`.
    fn update_variables(&self) {
        AdvisorHQ::update_variables(self);
    }
}

// Exposes the `Serializable` and `AdvisorInterface` interfaces, as the base advisor does.
crate::advisor::advisor_interfaces!(AdvisorHQ, base.base);
