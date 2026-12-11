//! The mayor's standing: AuraSimulatorInterface's mayor rating and AdvisorSystemInterface's advisors
//! with their current advices.

use std::collections::BTreeMap;

use super::{City, R};
use crate::snapshot;

/// One current advice of an advisor.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AdviceInfo {
    /// The advice's id in the advice exemplars.
    pub guid: i32,
    pub priority: i32,
}

crate::leaf_diff!(AdviceInfo);

snapshot! {
    /// The mayor rating and the advisors' current advices.
    pub struct MayorState {
        pub rating: i32,
        /// Number of advisors.
        pub advisor_count: u32,
        /// Every advisor's current advice ids (GUIDs), sorted ascending, all advisors together.
        pub advice_ids: Vec<i32>,
        /// Advisor id -> its current advices (sorted by guid).
        pub advices_by_advisor: BTreeMap<i32, Vec<i32>>,
    }
}

impl City {
    pub fn mayor_rating(&self) -> R<i32> {
        Ok(self.get("aura simulator", |c| c.get_aura_simulator())?.get_mayor_rating())
    }

    /// The ids of every advisor, ascending.
    pub fn advisor_ids(&self) -> R<Vec<i32>> {
        let sys = self.get("advisor system", |c| c.get_advisor_system())?;
        Ok(sys.get_advisors().keys().copied().collect())
    }

    /// The current advices of one advisor, sorted by guid then priority.
    pub fn current_advices(&self, advisor: i32) -> R<Vec<AdviceInfo>> {
        let sys = self.get("advisor system", |c| c.get_advisor_system())?;
        let a = sys.get_advisor(advisor).ok_or_else(|| format!("no advisor {advisor}"))?;
        let mut v: Vec<AdviceInfo> = a
            .get_current_advices()
            .keys()
            .map(|k| AdviceInfo { guid: k.0.get_guid(), priority: k.0.get_priority() })
            .collect();
        v.sort();
        Ok(v)
    }

    /// The mayor rating and the advice ids of every advisor.
    pub fn mayor(&self) -> R<MayorState> {
        let sys = self.get("advisor system", |c| c.get_advisor_system())?;
        let advisors = sys.get_advisors();
        let mut all = Vec::new();
        let mut by = BTreeMap::new();
        for (&id, a) in &advisors {
            let mut ids: Vec<i32> = a.get_current_advices().keys().map(|k| k.0.get_guid()).collect();
            ids.sort();
            all.extend_from_slice(&ids);
            by.insert(id, ids);
        }
        all.sort();
        Ok(MayorState {
            rating: self.mayor_rating()?,
            advisor_count: advisors.len() as u32,
            advice_ids: all,
            advices_by_advisor: by,
        })
    }
}
