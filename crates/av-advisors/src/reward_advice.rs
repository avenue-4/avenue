//! The reward advice: the trigger runs the Lua function `advices[index].condition` and keeps the result in the building's conditional status (spCivicBuildingSim, by the advice's GUID).

use av_iface::prelude::ctx;
use std::rc::{Rc, Weak};

use av_iface::*;

use crate::advice::{Advice, AdviceVirt};
use crate::advisors_helper::ADVString;
use crate::my_sim_balloon_advice::forward_sc4_advice;

/// Returns the CLSID identifying this advice class; does not modify the object.
pub const CLSID_REWARD_ADVICE: u32 = 0xaa37_1c32;
/// The flag that Init sets (`SetFlags(0x1000, 1)`).
pub const REWARD_ADVICE_INIT_FLAG: i32 = 0x1000;
/// COM()->GetClassObject of the advice's subject (`GetTrigger`, condition 1): CLSID and IID.
pub const CLSID_REWARD_ADVICE_SUBJECT: u32 = 0x6a26_d049;
pub const IID_REWARD_ADVICE_SUBJECT: u32 = 0x6a26_d050;
/// `lua_type` of string (`LUA_TSTRING`).
const LUA_TSTRING: i32 = 4;

use framework::cast::*;
use framework::x86::cvttsd2si as cvttsd2si32;

/// RewardAdvice (sizeof 0x140): Advice with no new fields.
pub struct RewardAdvice {
    me: Weak<RewardAdvice>,
    pub advice: Advice,
}

impl RewardAdvice {
    pub const CLASS_ID: u32 = CLSID_REWARD_ADVICE;

    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let v: Weak<dyn AdviceVirt> = me.clone();
            Self { me: me.clone(), advice: Advice::with_vthis(v) }
        })
    }

    /// Calls the base advice's `Init` and sets flag `0x1000` through the virtual `SetFlags`, unconditionally. Returns the base `Init`'s result.
    pub fn init(&self, index: i32) -> bool {
        let r = self.advice.init(index);
        self.advice.vt().set_flags(REWARD_ADVICE_INIT_FLAG, true);
        r
    }

    /// Evaluates the trigger with this advice as the context. Reads the building's conditional status for this GUID (or defaults to {1, 0, ""}), looks up `advices[index]` and calls its `condition`:
    /// - string result: the text (the localised string with tokens filled in, or the raw text) becomes the status name, and bits 0..1 are cleared;
    /// - number 0: bits 0..1 are set to 1;
    /// - number 1: status 6 is set and, unless bit 4 was already set, the advice's subject is created; returns true only if flag `0x80` is not set;
    /// - script error: the error message is built and discarded.
    ///   Then the conditional building status is updated, `SetTop` and `PopContextAdvice` run, and the result is returned. Without the table, `SetTop` and `PopContextAdvice` run and it returns false.
    pub fn get_trigger(&self) -> bool {
        let sys = ctx().advisor_system();
        let me: Rc<dyn AdviceInterface> = self.me.upgrade().expect("cSC4RewardAdvice vivo");
        sys.push_context_advice(Some(&me));
        let lua = sys.get_scripting_context().expect("GetScriptingContext");
        let civic = ctx().civic_building_sim();
        let guid = self.advice.guid();
        let mut st = match civic.get_conditional_building_status(guid.cast_unsigned()) {
            Some(s) => s,
            None => CivicBuildingSimulator_ConditionalBuildingStatus {
                category: 1,
                _pad1: 0,
                value_u16_2: 0,
                _pad2: 0,
                name: EngineString::new(),
            },
        };
        let top = lua.get_top();
        lua.get_global("advices");
        lua.get_n(-1);
        lua.push_number(f64::from(self.advice.index()));
        lua.get_table(-2);
        if !lua.is_table(-1) {
            lua.set_top(top);
            sys.pop_context_advice();
            return false;
        }
        lua.push_string("condition");
        lua.get_table(-2);
        let mut out = false;
        if lua.call_protected(0, 1) == 0 {
            if lua.type_(-1) == LUA_TSTRING {
                let text = lua.to_string(-1).unwrap_or_default();
                let mut adv = ADVString::new(&text);
                if adv.base.load(true, false) {
                    adv.base.convert_tokens(None, true);
                    st.name = EngineString::from_str(adv.base.string.as_str());
                } else {
                    st.name = EngineString::from_str(&text);
                }
                st.category &= 0xfc;
            } else if lua.is_number(-1) {
                match cvttsd2si32(lua.to_number(-1)) {
                    0 => st.category = (st.category & 0xfc) | 1,
                    1 => {
                        if st.category & 4 == 0 {
                            self.create_event_subject(guid);
                            out = true;
                        }
                        st.category = 6;
                    }
                    _ => {}
                }
            }
        } else {
            // The message is formatted and then discarded.
            let _msg = format!(
                "cSC4RewardAdvice::GetTrigger() -- error while executing a trigger script.\n Script GUID {:X}.",
                guid.cast_unsigned()
            );
        }
        civic.update_conditional_building_status(guid.cast_unsigned(), &st);
        lua.set_top(top);
        sys.pop_context_advice();
        if out {
            out = !self.advice.vt().check_flags(0x80);
        }
        out
    }

    /// Creates the subject for condition 1: looks up the building profile for this GUID, gets the event-subject class factory, sets its data1 and data2 from the profile's two costs, sets it as the event subject and releases it.
    /// The profile's costs are kept beside the building profile map (`BuildingProfileExt`) and returned by `GetBuildingProfileCosts`, which gives `None` where the profile lookup would return nothing. Only the low 32 bits of each 64-bit cost are used.
    fn create_event_subject(&self, guid: i32) {
        let costs = ctx().building_development_sim().get_building_profile_costs(guid.cast_unsigned());
        let subj = ctx()
            .create::<dyn AdviceSubjectInterface>(0x6a26_d049)
            .expect("GetClassObject(0x6a26d049): the original does not test");
        // The two costs default to 0 when there is no profile.
        let (plop, monthly) = costs.unwrap_or((0, 0));
        subj.set_data1(plop.trunc::<u32>());
        subj.set_data2(monthly.trunc::<u32>());
        let me: Rc<dyn AdviceInterface> = self.me.upgrade().expect("cSC4RewardAdvice vivo");
        me.set_event_subject(Some(&subj));
        drop(subj);
    }

    /// Not overridden: the base advice's link behaviour applies.
    pub fn do_link(&self, s: &EngineString) -> bool {
        self.advice.do_link(s)
    }

    /// Not overridden: the base advice's text update applies.
    pub fn update_text(&self) -> bool {
        self.advice.vt().refresh_text()
    }
}

forward_sc4_advice!(RewardAdvice, advice);

impl Object for RewardAdvice {
    // The interface lookup and the reference count come from the base advice and are answered by this object. This type adds no interfaces of its own.
    framework::interfaces! { RewardAdvice {
        dyn Serializable,
        dyn AdviceInterface,
        dyn Object,
    } }
}

// Cleanup runs the base advice's teardown, then drops the member.

#[cfg(test)]
mod tests {
    use super::*;

    /// Converts to a 32-bit integer by truncating toward zero; NaN and out-of-range values give `0x80000000`.
    #[test]
    fn cvttsd2si32_matches_x86() {
        assert_eq!(cvttsd2si32(1.9), 1);
        assert_eq!(cvttsd2si32(-0.9), 0);
        assert_eq!(cvttsd2si32(f64::NAN), i32::MIN);
        assert_eq!(cvttsd2si32(3e9), i32::MIN);
        assert_eq!(cvttsd2si32(-2147483648.5), i32::MIN);
    }
}
