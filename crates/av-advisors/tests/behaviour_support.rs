//! What the behaviour tests of the advisors share: the original's IDs (each cited where it is
//! read) and the delivery of one message to an object's MessageTarget2Interface face, as the message
//! server's dispatch does for a subscriber.

use av_api::msg::{self, MessageId};
use std::rc::Rc;

use av_testkit::api::*;

// Class IDs under which the advisor components are registered with the COM director.
pub const CLSID_ADVISOR_FINANCE: u32 = 0xaa52_92d7;
pub const CLSID_ADVISOR_SAFETY: u32 = 0xea19_e825;
pub const CLSID_ADVISOR_TRAFFIC: u32 = 0x4a3a_d3e1;
pub const CLSID_ADVISOR_UTILITY: u32 = 0xca2c_2a2f;
pub const CLSID_ADVISOR_CITY_PLANNING: u32 = 0x2a5f_877d;
pub const CLSID_ADVISOR_HQ: u32 = 0x6a5f_8755;
pub const CLSID_ADVISOR_BASE: u32 = 0xca09_f543;
pub const CLSID_ADVISOR_CITY_SITUATIONS: u32 = 0x4be3_72cd;
pub const CLSID_ADVISOR_SYSTEM: u32 = 0x4a0d_d616;
pub const CLSID_ADVICE: u32 = 0x8a09_f5f4;
pub const CLSID_ADVICE_SUBJECT: u32 = 0x6a26_d049;
pub const CLSID_REWARD_ADVICE: u32 = 0xaa37_1c32;

// Message types.
// `CityPostInit` is the message advisors subscribe to during base initialisation.
pub const MSG_CITY_POST_INIT: u32 = <msg::CityPostInit as MessageId>::ID;
/// Occupant inserted / removed. Raised when an occupant is inserted into the occupant manager.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// The advisor's self-update message.
pub const MSG_ADVISOR_SELF_UPDATE: u32 = <msg::AdvisorSelfUpdate as MessageId>::ID;
/// Receiving message 0xc2c09554 posts a self-update with arguments (2, 0).
pub const MSG_ADVISOR_BASE_REFRESH_TRIGGERS: u32 = <msg::OrdinanceOn as MessageId>::ID;
/// Adding an advisor to the system posts a notification with ID 0x8a09fa6a that carries the advisor.
pub const MSG_ADVISOR_ADDED: u32 = <msg::AdvisorLoaded as MessageId>::ID;

// Occupant type values, as returned for an occupant's type.
pub const OCCUPANT_BUILDING: u32 = 0x2781_28a0;
pub const OCCUPANT_FLORA: u32 = 0x7475_8926;

/// The twelve tax-rate global names, in `GetTaxRate(0..11)` order: the string literals used when updating the finance variables via `SetGlobalValue`.
pub const TAX_RATE_GLOBALS: [&str; 12] = [
    "g_tax_rate_r_low",
    "g_tax_rate_r_med",
    "g_tax_rate_r_high",
    "g_tax_rate_cs_low",
    "g_tax_rate_cs_med",
    "g_tax_rate_cs_high",
    "g_tax_rate_co_med",
    "g_tax_rate_co_high",
    "g_tax_rate_i_resource",
    "g_tax_rate_i_dirty",
    "g_tax_rate_i_manufacturing",
    "g_tax_rate_i_hightech",
];

/// `DoMessage` of `obj`'s MessageTarget2Interface face with a new message of type `id`: what the server
/// does for a subscriber (the advisors subscribe in Init, which reads the Lua tables).
// Callers in other test files hand the payload over by value.
#[allow(clippy::needless_pass_by_value, reason = "67 call sites pass a freshly built Msg by value")]
pub fn deliver<T: Object + ?Sized>(obj: &Rc<T>, id: u32, payload: Msg) -> bool {
    let target = obj.role::<dyn MessageTarget2Interface>().expect("the object answers cIGZMessageTarget2");
    target.do_message(&payload.message(id))
}
