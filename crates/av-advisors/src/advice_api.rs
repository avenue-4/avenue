//! Collects the `LUAExtension_*` functions and `gAdviceMessageBox`.
//! This port differs from the original C++ design in the following ways, because of its own types:
//! - Each Lua C function receives the `ISCLua` from the owner of the Lua state's extra slot. The trampoline lives in the `script` crate, using the same convention as `av_lib::lua_help`. No reference count changes are needed for that
//!   lookup.
//! - User data for subjects and strings in Lua follows `my_sim.rs`: a leaked `Box<Rc<dyn AdviceSubjectInterface>>` and a leaked `Box<EngineString>`, with the reference taken before `PushUserData`.
//! - `ISCLua::to_user_tag` returns a u32. The tag is read from the pointer returned by `to_user_data`.
//! - The advisor system singleton is `SL::spAdvisorSystem`. `SL::spRenderer` is an `Rc<dyn Any>` holding an `Rc<dyn Render3DInterface>`, and the camera control is an `Rc<dyn CameraControlInterface>`.
//! - The local date is the framework's `SharedDate` (`framework::date`, re-exported by av_iface).

use av_iface::prelude::ctx;
use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::CameraControlInterface;
use av_iface::*;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};
use framework::string::EngineString;

/// IID of `ISCLua` requested from the owner of the `lua_State`.
pub const K_IID_ISCLUA: u32 = 0xEA10_C4A2;
/// `LUA_TNUMBER` of Lua 5.0 (type tag 3).
const LUA_TNUMBER: i32 = 3;
/// The new-building event ID.
pub const EVENT_BUILDING_ADDED: i32 = -900822650;
/// `200/π` as a float, stored as this bit pattern.
const K_SLOPE_SCALE: f32 = f32::from_bits(0x427e_a5b7);
/// `d_100a20320`: the difficulty as a Lua number (read from the binary: 0.0, 1.0, 2.0).
const K_DIFFICULTY: [f64; 3] = [0.0, 1.0, 2.0];

// ---------------------------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------------------------

use framework::x86::cvttsd2si64;

use framework::x86::cvttsd2si as cvttsd2si32;

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si64;

/// The advisor system singleton. No null check is made.
fn sys() -> Rc<dyn AdvisorSystemInterface> {
    ctx().advisor_system()
}

/// `SL::spMS2` as MessageServer2Interface (the same as in `my_sim.rs`).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `SL::spRenderer` as Render3DInterface (null: `None`, like the original's test).
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// The camera control returned by `get_camera_control`, as the injection interface.
fn camera_control(r: &dyn Render3DInterface) -> Option<Rc<dyn CameraControlInterface>> {
    r.get_camera_control()
}

/// A subject's user data: leaked `Box<Rc<dyn AdviceSubjectInterface>>` (convention of `my_sim.rs`).
fn leak_subject(s: &Rc<dyn AdviceSubjectInterface>) -> *mut c_void {
    Box::into_raw(Box::new(s.clone())).cast::<c_void>()
}

/// An EngineString's user data: leaked `Box<EngineString>` (convention of `my_sim.rs`).
fn leak_string(s: EngineString) -> *mut c_void {
    Box::into_raw(Box::new(s)).cast::<c_void>()
}

/// `ToUserTag(idx)` = `*(void**)ToUserData(idx)`, read as the subject of [`leak_subject`].
fn user_tag_subject(lua: &dyn LuaInterface, idx: i32) -> Option<Rc<dyn AdviceSubjectInterface>> {
    let ud = lua.to_user_data(idx);
    if ud.is_null() {
        return None;
    }
    // SAFETY: the user data with the subject tag holds the pointer from `leak_subject` (8 B).
    let p = unsafe { *(ud as *const *mut c_void) };
    // SAFETY: the user data with the subject tag holds the pointer from `leak_subject`; non-null here, and the leaked `Rc` lives until the tag is collected.
    if p.is_null() { None } else { Some(unsafe { &*(p as *const Rc<dyn AdviceSubjectInterface>) }.clone()) }
}

/// The advisor for the context advice: the advisor with the ID of the context advice.
fn context_advisor(sys: &dyn AdvisorSystemInterface) -> Option<Rc<dyn AdvisorInterface>> {
    let advice = sys.get_context_advice().expect("GetContextAdvice: the original does not test");
    sys.get_advisor(advice.get_advisor_id())
}

/// The interface lookup (MySimInterface, 0x0a1da42f) on the advisor.
fn as_my_sim(a: &dyn AdvisorInterface) -> Option<Rc<dyn MySimInterface>> {
    a.as_my_sim()
}

/// The interface lookup (OccupantInterface, 0x26bb767e) on the subject's object.
fn as_occupant(u: &Rc<dyn Object>) -> Option<Rc<dyn OccupantInterface>> {
    av_iface::handle_occupant(u)
}

/// Shows a message box through the window manager service, passing the text, then the title, with flags 0, `true`, and 0. The service is not null-checked.
pub fn g_advice_message_box(title: &str, text: &str) {
    let wm = av_win::services::wm().expect("cRZSysServPtr<cIGZWinMgr>: the original does not test");
    wm.msg_box(text, title, 0);
}

/// Shows the context advice in a message box titled `game.advice_info()`. With no context advice, the text is 'No context advice available...\n'. With one, the text is formatted with the advisor's name (found from the advice's advisor ID) and the advice's title. Returns 0.
pub fn lua_extension_advice_info(_lua: &dyn LuaInterface) -> i32 {
    let sys = sys();
    let advice = sys.get_context_advice();
    let mut text = String::from("No context advice available...\n");
    if let Some(advice) = advice {
        let advisor = sys.get_advisor(advice.get_advisor_id()).expect("GetAdvisor: the original does not test");
        let name = advisor.get_name();
        let title = advice.get_text_title();
        text = format!("\tAdvisor : {}\n\tAdvice title : {}\n ", name.as_str(), title.as_str());
    }
    g_advice_message_box("game.advice_info()", &text);
    0
}

/// The two numbers on top (`GetTop() >= 2`, `Type(-1) == Type(-2) == LUA_TNUMBER`), read
/// as (months ago, history type): ToNumber(-1), ToNumber(-2).
fn trend_args(lua: &dyn LuaInterface) -> Option<(f64, f64)> {
    if lua.get_top() < 2 || lua.type_(-1) != LUA_TNUMBER || lua.type_(-2) != LUA_TNUMBER {
        return None;
    }
    let months = lua.to_number(-1);
    let kind = lua.to_number(-2);
    Some((months, kind))
}

/// `DayNumber() + (int)(long)months * -30` (`trend_slope/trend_value`: 32-bit `imul`).
fn months_back(day: u32, months: f64) -> u32 {
    day.wrapping_add((cvttsd2si64(months).trunc::<i32>()).wrapping_mul(-30).cast_unsigned())
}

/// Start day of the trend window: `day` minus `(months as i32) * 30 - 1`, computed in `f32` and truncated back to a whole number.
fn count_start(day: u32, months: f64) -> u32 {
    let back = (cvttsd2si64(months).trunc::<i32>()).wrapping_mul(30).wrapping_sub(1).to_f32_lossy();
    cvttss2si64(u64::from(day).to_f32_lossy() - back).trunc::<u32>()
}

/// Converts a slope to the trend scale: `atan(slope) * 63.66183` (200/π), computed in `f32` with the platform arctangent.
fn slope_scale(slope: f32) -> f32 {
    framework::x86_libm::atanf(slope) * K_SLOPE_SCALE
}

/// The simulation's date, taken from the simulator's sim date.
fn sim_date(sim: &dyn SimulatorInterface) -> SharedDate {
    SharedDate::new(sim.get_sim_date().expect("GetSimDate: the original does not test").day_number())
}

/// Lua `trend_slope`: with a simulator, a history warehouse, and two numeric arguments, gets the trend of the type over the last `30 * months` days up to today, then pushes `atan(slope) * 200/π` as a float. Otherwise pushes 0. Returns 1.
pub fn lua_extension_trend_slope(lua: &dyn LuaInterface) -> i32 {
    let mut slope = 0.0f32;
    let mut intercept = 0.0f32; // l40: int 0 in the original, passed as float&.
    let r = match (ctx().try_simulator(), ctx().try_history_warehouse()) {
        (Some(sim), Some(hw)) => match trend_args(lua) {
            Some((months, kind)) => {
                let now = sim_date(&*sim);
                let start = SharedDate::new(months_back(now.day_number(), months));
                hw.get_trend(cvttsd2si64(kind).trunc::<u32>(), &start, &now, &mut slope, &mut intercept);
                slope = slope_scale(slope);
                f64::from(slope)
            }
            None => 0.0,
        },
        _ => 0.0,
    };
    lua.push_number(r);
    1
}

/// Lua `trend_value`: pushes the trend point for the type at `today - 30 * months`. Without services or arguments, pushes 0. Returns 1.
pub fn lua_extension_trend_value(lua: &dyn LuaInterface) -> i32 {
    let mut v = 0.0f32;
    let r = match (ctx().try_simulator(), ctx().try_history_warehouse()) {
        (Some(sim), Some(hw)) => match trend_args(lua) {
            Some((months, kind)) => {
                let now = sim_date(&*sim);
                let at = SharedDate::new(months_back(now.day_number(), months));
                hw.get_point(cvttsd2si64(kind).trunc::<u32>(), &at, &mut v);
                f64::from(v)
            }
            None => 0.0,
        },
        _ => 0.0,
    };
    lua.push_number(r);
    1
}

/// Lua `trend_count`: counts over the window from `today - (30 * months - 1)`, computed in `f32`, up to today. Returns 1.
pub fn lua_extension_trend_count(lua: &dyn LuaInterface) -> i32 {
    let mut v = 0.0f32;
    let r = match (ctx().try_simulator(), ctx().try_history_warehouse()) {
        (Some(sim), Some(hw)) => match trend_args(lua) {
            Some((months, kind)) => {
                let now = sim_date(&*sim);
                let start = SharedDate::new(count_start(now.day_number(), months));
                hw.get_count(cvttsd2si64(kind).trunc::<u32>(), &start, &now, &mut v);
                f64::from(v)
            }
            None => 0.0,
        },
        _ => 0.0,
    };
    lua.push_number(r);
    1
}

/// Lua `camera_jump`: the argument is a subject, which must be user data whose tag matches the subject data tag. Without a location, the target is the occupant's position. With a location, the target is `x * cell width`, the terrain altitude at `(x, z)`, and `z * cell width`. Sets the camera's view target to that position. Any failure shows an error box. Returns 0.
pub fn lua_extension_camera_jump(lua: &dyn LuaInterface) -> i32 {
    let sys = sys();
    let _ = sys.get_context_advice();
    let ok = 'jump: {
        if lua.get_top() <= 0 || !lua.is_user_data(-1) || lua.to_user_data(-1).is_null() {
            break 'jump false;
        }
        let tag = lua.tag(-1);
        if tag != sys.get_data_tag(0) {
            break 'jump false;
        }
        let Some(r) = sl_renderer() else { break 'jump false };
        let Some(cc) = camera_control(&*r) else { break 'jump false };
        let subj = user_tag_subject(lua, -1).expect("ToUserTag: the original does not test");
        let mut pos = Vector3 { x: 0.0, y: 0.0, z: 0.0 }; // k_zero
        if subj.has_location() {
            let terrain = ctx().terrain();
            let lx = subj.get_location_x();
            pos.x = lx * terrain.cell_width();
            let lz = subj.get_location_z();
            pos.z = lz * terrain.cell_width();
            pos.y = terrain.get_altitude(pos.x, pos.z);
            cc.set_view_target_position(&pos);
        } else {
            if subj.get_object_a().is_none() {
                break 'jump false;
            }
            let obj = subj.get_object_a().expect("GetObjectA");
            let Some(occ) = as_occupant(&obj) else { break 'jump false };
            let mut p = [pos.x, pos.y, pos.z];
            occ.get_position(&mut p);
            pos = Vector3 { x: p[0], y: p[1], z: p[2] };
            cc.set_view_target_position(&pos);
        }
        true
    };
    if !ok {
        g_advice_message_box("game.LUAExtension_camera_jump()", "The subject for camera jump is unknown...");
    }
    0
}

/// Lua `camera_zoom`: with a number and a camera control, sets the zoom to that number as a float. Otherwise shows an error box. Returns 0.
pub fn lua_extension_camera_zoom(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    let cc =
        if lua.get_top() > 0 && lua.is_number(-1) { sl_renderer().and_then(|r| camera_control(&*r)) } else { None };
    match cc {
        Some(cc) => {
            let z = lua.to_number(-1);
            cc.set_zoom(z.to_f32_lossy());
        }
        None => g_advice_message_box(
            "game.LUAExtension_camera_zoom()",
            "'zoom_level' was not specified or valid range of zooms.",
        ),
    }
    0
}

/// The top stack value as an ordinance ID: requires a value on the stack and that it is a number,
/// then converts that number to an integer.
fn ordinance_arg(lua: &dyn LuaInterface) -> Option<u32> {
    if lua.get_top() > 0 && lua.is_number(-1) { Some(cvttsd2si64(lua.to_number(-1)).trunc::<u32>()) } else { None }
}

/// Lua `ordinance_is_on`: pushes 1.0 if the ordinance is on, otherwise nil. Returns 1.
pub fn lua_extension_ordinance_is_on(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    match ctx().try_ordinance_sim() {
        Some(o) => match ordinance_arg(lua) {
            Some(id) if o.is_ordinance_on(id) => lua.push_number(1.0),
            _ => lua.push_nil(),
        },
        None => lua.push_nil(),
    }
    1
}

/// Lua `ordinance_set_off`: turns the ordinance off. Returns 0.
pub fn lua_extension_ordinance_set_off(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    if let Some(o) = ctx().try_ordinance_sim()
        && let Some(id) = ordinance_arg(lua)
    {
        o.set_ordinance_on(id, false);
    }
    0
}

/// Lua `ordinance_set_on`: turns the ordinance on. Returns 0.
pub fn lua_extension_ordinance_set_on(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    if let Some(o) = ctx().try_ordinance_sim()
        && let Some(id) = ordinance_arg(lua)
    {
        o.set_ordinance_on(id, true);
    }
    0
}

/// Lua `ordinance_is_available`: pushes 1.0 if the ordinance is available, otherwise nil. Returns 1.
pub fn lua_extension_ordinance_is_available(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    match ctx().try_ordinance_sim() {
        Some(o) => match ordinance_arg(lua) {
            Some(id) if o.is_ordinance_available(id) => lua.push_number(1.0),
            _ => lua.push_nil(),
        },
        None => lua.push_nil(),
    }
    1
}

/// Common body of `ordinance_description` and `ordinance_name`: looks up the ordinance by ID. The new
/// string is pushed to Lua as user data. Without an ordinance or argument, nil.
fn ordinance_text(lua: &dyn LuaInterface, text: fn(&dyn Ordinance) -> EngineString) -> i32 {
    let sys = sys();
    let _ = sys.get_context_advice();
    match ctx().try_ordinance_sim() {
        Some(o) => match ordinance_arg(lua).and_then(|id| o.get_ordinance_by_id(id)) {
            Some(ord) => {
                let s = text(&*ord);
                let tag = sys.get_data_tag(1);
                lua.push_user_data(leak_string(s), tag);
            }
            None => lua.push_nil(),
        },
        None => lua.push_nil(),
    }
    1
}

/// Lua `ordinance_description`: pushes the ordinance's description. Returns 1.
pub fn lua_extension_ordinance_description(lua: &dyn LuaInterface) -> i32 {
    ordinance_text(lua, av_iface::Ordinance::get_description)
}

/// Lua `ordinance_name`: pushes the ordinance's name. Returns 1.
pub fn lua_extension_ordinance_name(lua: &dyn LuaInterface) -> i32 {
    ordinance_text(lua, av_iface::Ordinance::get_name)
}

/// Pushes an ordinance cost as a number. `which` 0 gives the enactment income, 1 the retracement income, and 2 the monthly adjusted income. Any other value, or a failed lookup, pushes 0. Returns 1.
pub fn lua_extension_ordinance_cost(lua: &dyn LuaInterface, which: i32) -> i32 {
    let _ = sys().get_context_advice();
    let ord = match ctx().try_ordinance_sim() {
        Some(o) => ordinance_arg(lua).and_then(|id| o.get_ordinance_by_id(id)),
        None => None,
    };
    let v = match ord {
        Some(ord) => match which {
            2 => ord.get_monthly_adjusted_income().to_f64_lossy(),
            1 => ord.get_retracment_income().to_f64_lossy(),
            0 => ord.get_enactment_income().to_f64_lossy(),
            _ => 0.0,
        },
        None => 0.0,
    };
    lua.push_number(v);
    1
}

pub fn lua_extension_ordinance_enact_fee(lua: &dyn LuaInterface) -> i32 {
    lua_extension_ordinance_cost(lua, 0);
    1
}

pub fn lua_extension_ordinance_repeal_fee(lua: &dyn LuaInterface) -> i32 {
    lua_extension_ordinance_cost(lua, 1);
    1
}

pub fn lua_extension_ordinance_monthly_cost(lua: &dyn LuaInterface) -> i32 {
    lua_extension_ordinance_cost(lua, 2);
    1
}

/// Lua `event_feedback`: with a context advice, builds a message by hand, because its type is the advice's event ID, whatever that is. The type is the event ID, the subject of the event is attached as its `Object` interface (the typed slot), and data1 is set to 0. If a number is on top of the stack, data1 is set to that number. The message is posted to the message service. Returns 0.
pub fn lua_extension_event_feedback(lua: &dyn LuaInterface) -> i32 {
    let Some(advice) = sys().get_context_advice() else { return 0 };
    let msg = StandardMessage::new();
    msg.set_type(advice.get_event_id().cast_unsigned());
    if let Some(subj) = advice.get_event_subject() {
        msg.set_unknown(Some(subj as Rc<dyn Object>));
    }
    msg.set_data(1, 0);
    if lua.get_top() != 0 && lua.is_number(-1) {
        msg.set_data(1, cvttsd2si64(lua.to_number(-1)).cast_unsigned());
    }
    let msg: MessageRef = msg;
    sl_ms2().expect("SL::spMS2: the original does not test").message_post(&msg, false);
    0
}

/// Lua `expire_advice`: sets flag bit 8 on the context advice. Returns 0.
pub fn lua_extension_expire_advice(_lua: &dyn LuaInterface) -> i32 {
    if let Some(advice) = sys().get_context_advice() {
        advice.set_flags(8, true);
    }
    0
}

/// Lua `retire_advice`: the advisor of the context advice retires it. Returns 0.
pub fn lua_extension_retire_advice(_lua: &dyn LuaInterface) -> i32 {
    let sys = sys();
    if let Some(advice) = sys.get_context_advice()
        && let Some(advisor) = sys.get_advisor(advice.get_advisor_id())
    {
        advisor.retire_advice(Some(&advice));
    }
    0
}

/// Lua `advice_subject`: pushes a clone of the event's subject as user data, tagged with the subject data tag. Without a subject, or if cloning fails, pushes null user data with tag 0. The advice itself is not null-checked. Returns 1.
pub fn lua_extension_advice_subject(lua: &dyn LuaInterface) -> i32 {
    let sys = sys();
    let advice = sys.get_context_advice().expect("GetContextAdvice: the original does not test");
    let pushed = match advice.get_event_subject() {
        Some(s) => {
            if let Some(c) = AdviceSubjectInterface::clone(&*s) {
                let p = leak_subject(&c);
                lua.push_user_data(p, sys.get_data_tag(0));
                true
            } else {
                false
            }
        }
        None => false,
    };
    if !pushed {
        lua.push_user_data(std::ptr::null_mut(), 0);
    }
    1
}

/// Lua `trigger_event`: with a number, pushes that event ID to the advisor system with data 0. Otherwise shows an error box. Returns 0.
pub fn lua_extension_trigger_event(lua: &dyn LuaInterface) -> i32 {
    let sys = sys();
    if lua.get_top() > 0 && lua.is_number(-1) {
        let n = lua.to_number(-1);
        sys.push_event(cvttsd2si32(n), None);
    } else {
        g_advice_message_box(
            "LUAExtension_trigger_event()",
            "'eventGUID' was not specified or was not a valid number.",
        );
    }
    0
}

/// Lua `game_difficulty`: maps the city's difficulty level (0 to 2) through a lookup table. Without a city, or for a level outside that range, pushes -1. Returns 1.
pub fn lua_extension_game_difficulty(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    let v = match ctx().try_city() {
        None => -1.0,
        Some(city) => {
            let d = city.get_difficulty_level().cast_unsigned();
            if d < 3 { K_DIFFICULTY[d as usize] } else { -1.0 }
        }
    };
    lua.push_number(v);
    1
}

/// Lua `building_is_group`: the subject is argument 1 and must be user data with a subject tag. The group is argument 2. If the subject's occupant is in that group, pushes 1.0. Otherwise pushes nil. Returns 1.
pub fn lua_extension_building_is_group(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    let yes = 'g: {
        if lua.get_top() < 2 || !lua.is_user_data(1) || !lua.is_number(2) {
            break 'g false;
        }
        let subj = user_tag_subject(lua, 1);
        let group = lua.to_number(2);
        let Some(subj) = subj else { break 'g false };
        if subj.get_object_a().is_none() {
            break 'g false;
        }
        let obj = subj.get_object_a().expect("GetObjectA");
        let Some(occ) = as_occupant(&obj) else { break 'g false };
        if !occ.is_occupant_group(cvttsd2si64(group).trunc::<u32>()) {
            break 'g false;
        }
        lua.push_number(1.0);
        true
    };
    if !yes {
        lua.push_nil();
    }
    1
}

/// Lua `building_distance`: if the event's subject exists and the event is `EVENT_BUILDING_ADDED`, pushes the subject's data1 as an unsigned number. Otherwise pushes nil. Returns 1.
pub fn lua_extension_building_distance(lua: &dyn LuaInterface) -> i32 {
    let advice = sys().get_context_advice().expect("GetContextAdvice: the original does not test");
    match advice.get_event_subject() {
        Some(s) if advice.get_event_id() == EVENT_BUILDING_ADDED => {
            lua.push_number(f64::from(s.get_data1().cast_unsigned()));
        }
        _ => lua.push_nil(),
    }
    1
}

/// Lua `disaster_distance`: pushes the event subject's data1 as an unsigned number. Without a subject, pushes nil. Returns 1.
pub fn lua_extension_disaster_distance(lua: &dyn LuaInterface) -> i32 {
    let advice = sys().get_context_advice().expect("GetContextAdvice: the original does not test");
    match advice.get_event_subject() {
        Some(s) => lua.push_number(f64::from(s.get_data1().cast_unsigned())),
        None => lua.push_nil(),
    }
    1
}

/// Common body of the mysim_*: the context's advisor, a number on top, QI MySimInterface (without a null test
/// on the advisor, as the original) and `PushNumber` of `f(mysim, id)`; otherwise nil.
fn mysim_query(lua: &dyn LuaInterface, f: fn(&dyn MySimInterface, u32) -> f64) -> i32 {
    let advisor = context_advisor(&*sys());
    if lua.get_top() > 0 && lua.is_number(-1) {
        let advisor = advisor.expect("GetAdvisor: the original does not test");
        match as_my_sim(&*advisor) {
            Some(ms) => {
                let id = cvttsd2si64(lua.to_number(-1)).trunc::<u32>();
                let v = f(&*ms, id);
                lua.push_number(v);
            }
            None => lua.push_nil(),
        }
    } else {
        lua.push_nil();
    }
    1
}

/// Lua `mysim_closest_building`: pushes the distance to the closest building for the given ID, as an unsigned number. Returns 1.
pub fn lua_extension_mysim_closest_building(lua: &dyn LuaInterface) -> i32 {
    mysim_query(lua, |m, id| f64::from(m.distance_to_closest(id).cast_unsigned()))
}

/// Lua `mysim_closest_special`: pushes the distance to the closest special building for the given ID. Returns 1.
pub fn lua_extension_mysim_closest_special(lua: &dyn LuaInterface) -> i32 {
    mysim_query(lua, |m, id| f64::from(m.distance_to_closest_special(id)))
}

/// Lua `mysim_local_school_grade`: pushes the local school grade for the given ID, multiplied by 100. Returns 1.
pub fn lua_extension_mysim_local_school_grade(lua: &dyn LuaInterface) -> i32 {
    mysim_query(lua, |m, id| f64::from(m.local_school_grade(id) * 100.0f32))
}

/// Like `mysim_local_school_grade`, but for the local hospital grade. Unlike the school version, a null advisor gives nil. Returns 1.
pub fn lua_extension_mysim_local_hospital_grade(lua: &dyn LuaInterface) -> i32 {
    let advisor = context_advisor(&*sys());
    if lua.get_top() > 0 {
        let num = lua.is_number(-1);
        match advisor {
            Some(a) if num => match as_my_sim(&*a) {
                Some(ms) => {
                    let id = cvttsd2si64(lua.to_number(-1)).trunc::<u32>();
                    lua.push_number(f64::from(ms.local_hospital_grade(id) * 100.0f32));
                }
                None => lua.push_nil(),
            },
            _ => lua.push_nil(),
        }
    } else {
        lua.push_nil();
    }
    1
}

/// If the context's advisor is a `MySim` advisor, calls `CreateDispatchTool` on it. Returns 0.
pub fn lua_extension_mysim_dispatch_tool(_lua: &dyn LuaInterface) -> i32 {
    if let Some(a) = context_advisor(&*sys())
        && let Some(ms) = as_my_sim(&*a)
    {
        ms.create_dispatch_tool();
    }
    0
}

/// Lua 5.0's string type tag, the value `Type(-1)` returns for a string (4).
const LUA_TSTRING: i32 = 4;
/// The city-planning advisor (id 23), which holds the landmark map, looked up in `reward_instance_count`.
const ADVISOR_ID_CITY_PLANNING: i32 = 23;
/// Title of the `unlock_reward_building` message box.
pub const K_UNLOCK_TITLE: &str = "LUAExtension_unlock_reward_building()";
/// Text of the `unlock_reward_building` message box.
pub const K_UNLOCK_TEXT: &str = "'buildingGUID' was not specified or was not a valid number.";

/// With a context advisor and a number on top, converts the top value to a number, draws a uniform random double in [0.0, 100.0] from the game's random generator, and pushes 1.0 if the chance (rounded to f32 precision) is greater than the draw. A NaN chance gives nil. In every other case pushes nil. Returns 1.
pub fn lua_extension_random_chance(lua: &dyn LuaInterface) -> i32 {
    let sys = sys();
    let hit = sys.get_context_advice().is_some() && lua.get_top() > 0 && lua.is_number(-1) && {
        let chance = lua.to_number(-1);
        let roll = sys.get_random().borrow_mut().random_double_range_uniform(0.0, 100.0);
        f64::from(chance.to_f32_lossy()) > roll
    };
    if hit {
        lua.push_number(1.0);
    } else {
        lua.push_nil();
    }
    1
}

/// Reads the GUID from the top of the stack: a string is parsed as a hex number; a number is truncated to 64 bits and its low 32 bits are kept. Without an argument, or with any other type, returns `None`.
fn reward_guid_arg(lua: &dyn LuaInterface) -> Option<u32> {
    if lua.get_top() <= 0 {
        return None;
    }
    match lua.type_(-1) {
        LUA_TNUMBER => Some(cvttsd2si64(lua.to_number(-1)).trunc::<u32>()),
        LUA_TSTRING => {
            let s = lua.to_string(-1).unwrap_or_default();
            Some(av_win::controls::grid::script::ato_uint32_hex_a(s.as_bytes()))
        }
        _ => None,
    }
}

/// Without a civic building sim or without a GUID (0 too), pushes 0.0. With the building's conditional state, pushes its count (the unsigned 16-bit field at offset 2). Without a state, pushes the landmark count from the city-planning advisor's landmark map if it has a landmark, else 0. Returns 1.
pub fn lua_extension_reward_instance_count(lua: &dyn LuaInterface) -> i32 {
    let Some(civic) = ctx().try_civic_building_sim() else {
        lua.push_number(0.0);
        return 1;
    };
    // The instance pointer is read here, but only used when there is no building state.
    let sys = ctx().try_advisor_system();
    let id = match reward_guid_arg(lua) {
        Some(id) if id != 0 => id,
        _ => {
            lua.push_number(0.0);
            return 1;
        }
    };
    if let Some(st) = civic.get_conditional_building_status(id) {
        lua.push_number(f64::from(st.value_u16_2));
        return 1;
    }
    let advisor =
        sys.expect("cSC4AdvisorSystem::spInstance: the original does not test").get_advisor(ADVISOR_ID_CITY_PLANNING);
    let planning = advisor.and_then(|a| crate::advisor_city_planning::AdvisorCityPlanning::concrete(&a));
    match planning {
        Some(p) if p.has_landmark(id.cast_signed()) => {
            lua.push_number(f64::from(p.get_landmark_count(id.cast_signed())));
        }
        _ => lua.push_number(0.0),
    }
    1
}

/// With a number on top (converted before the civic building sim is checked; the GUID is truncated to 32 bits), copies bytes 0 to 3 and the string from the building's state (without a state, the count is 0), sets the flags to 2 (assigned, not OR-ed), and updates the conditional building status. Without a number, shows the error box. Returns 0.
/// Byte 1 is zeroed when there is no state. Nothing reads it, since the simulator's read and write use bytes 0 and 2.
pub fn lua_extension_unlock_reward_building(lua: &dyn LuaInterface) -> i32 {
    if lua.get_top() > 0 && lua.is_number(-1) {
        let n = lua.to_number(-1);
        if let Some(civic) = ctx().try_civic_building_sim() {
            let id = cvttsd2si32(n).cast_unsigned();
            let mut st = CivicBuildingSimulator_ConditionalBuildingStatus {
                category: 0,
                _pad1: 0,
                value_u16_2: 0,
                _pad2: 0,
                name: EngineString::new(),
            };
            match civic.get_conditional_building_status(id) {
                Some(found) => {
                    st.category = found.category;
                    st._pad1 = found._pad1;
                    st.value_u16_2 = found.value_u16_2;
                    st.name = EngineString::from_str(found.name.as_str());
                }
                None => st.value_u16_2 = 0,
            }
            st.category = 2;
            civic.update_conditional_building_status(id, &st);
        }
    } else {
        g_advice_message_box(K_UNLOCK_TITLE, K_UNLOCK_TEXT);
    }
    0
}

/// Without a civic building sim or without a GUID (0 too), pushes 0.0. Without a state, pushes 1.0. With a state that has bit 2 set, pushes 2.0. A state without bit 2 pushes nothing but still returns 1; this quirk is intentionally kept. Returns 1.
pub fn lua_extension_get_reward_building_state(lua: &dyn LuaInterface) -> i32 {
    let Some(civic) = ctx().try_civic_building_sim() else {
        lua.push_number(0.0);
        return 1;
    };
    match reward_guid_arg(lua) {
        Some(id) if id != 0 => match civic.get_conditional_building_status(id) {
            None => lua.push_number(1.0),
            Some(st) if st.category & 2 != 0 => lua.push_number(2.0),
            Some(_) => {}
        },
        _ => lua.push_number(0.0),
    }
    1
}

/// With a city, fetches the regional city (even when there is no city) and compares its tutorial GUID with the number at index 1 (its low 32 bits). If the number is -1 or missing, checks that the tutorial GUID is not -1. Pushes 0.0 or 1.0. Returns 1.
pub fn lua_extension_is_tutorial(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    let city = ctx().try_city();
    let regional = ctx().sc4().get_regional_city();
    let yes = match (city, regional) {
        (Some(_), Some(rc)) => {
            if lua.get_top() > 0 && lua.type_(1) == LUA_TNUMBER {
                let want = cvttsd2si64(lua.to_number(1)).trunc::<i32>();
                if want == -1 { rc.get_tutorial_guid() != -1 } else { rc.get_tutorial_guid() == want }
            } else {
                rc.get_tutorial_guid() != -1
            }
        }
        _ => false,
    };
    lua.push_number(f64::from(u8::from(yes)));
    1
}

/// Takes the subject on top of the stack, which must be user data with the default data tag. Its user tag is the pointer stored at the start of the user data (see [`user_tag_subject`]). Its object, looked up twice, is queried for the neighbour-deal interface and, if present, its `Cancel` is called. Returns 0.
pub fn lua_extension_nd_cancel(lua: &dyn LuaInterface) -> i32 {
    let sys = sys();
    let _ = sys.get_context_advice();
    if lua.get_top() > 0
        && lua.is_user_data(-1)
        && !lua.to_user_data(-1).is_null()
        && lua.tag(-1) == sys.get_data_tag(0)
        && let Some(subj) = user_tag_subject(lua, -1)
        && subj.get_object_a().is_some()
    {
        let obj = subj.get_object_a().expect("GetObjectA");
        if let Some(deal) = framework::concrete_slot::role_of::<dyn NeighborDealInterface, _>(&obj) {
            deal.cancel();
        }
    }
    0
}

/// With two numbers (the top one and the one below it, each converted in that order), returns the combined GUID as a number, using the low 32 bits of each input. Otherwise returns -1.0. Returns 1.
pub fn lua_extension_combine_guids(lua: &dyn LuaInterface) -> i32 {
    if lua.get_top() >= 2 && lua.is_number(-1) && lua.is_number(-2) {
        let top = lua.to_number(-1);
        let second = lua.to_number(-2);
        let v = crate::advisors_helper::g_combine_guids(
            cvttsd2si64(top).trunc::<i32>(),
            cvttsd2si64(second).trunc::<i32>(),
        );
        lua.push_number(f64::from(v));
    } else {
        lua.push_number(-1.0);
    }
    1
}

/// The function of an entry: the original's `lua_CFunction` with the cISCLua of the state already resolved
/// (module convention: the `lua_State*` -> cISCLua trampoline is from the `script` crate).
pub type LuaExtensionFn = fn(&dyn LuaInterface) -> i32;

/// A Lua extension entry: its name, its function, and a flag byte. Advisor-system registration reads the flag: 0 puts the function in the "game" table, 1 leaves it global.
#[derive(Clone, Copy)]
pub struct LuaExtensionEntry {
    pub name: &'static str,
    pub function: LuaExtensionFn,
    pub global: bool,
}

/// The extension entries in registration order. The first 35 have flag 0 (game table); the last three have flag 1 (global).
const COLLECTOR_ENTRIES: [(&str, LuaExtensionFn, bool); 38] = [
    ("advice_info", lua_extension_advice_info, false),
    ("trend_value", lua_extension_trend_value, false),
    ("trend_slope", lua_extension_trend_slope, false),
    ("trend_count", lua_extension_trend_count, false),
    ("camera_jump", lua_extension_camera_jump, false),
    ("camera_zoom", lua_extension_camera_zoom, false),
    ("ordinance_is_on", lua_extension_ordinance_is_on, false),
    ("ordinance_set_off", lua_extension_ordinance_set_off, false),
    ("ordinance_set_on", lua_extension_ordinance_set_on, false),
    ("ordinance_is_available", lua_extension_ordinance_is_available, false),
    ("ordinance_name", lua_extension_ordinance_name, false),
    ("ordinance_description", lua_extension_ordinance_description, false),
    ("ordinance_enact_fee", lua_extension_ordinance_enact_fee, false),
    ("ordinance_repeal_fee", lua_extension_ordinance_repeal_fee, false),
    ("ordinance_monthly_cost", lua_extension_ordinance_monthly_cost, false),
    ("difficulty_level", lua_extension_game_difficulty, false),
    ("event_feedback", lua_extension_event_feedback, false),
    ("expire_advice", lua_extension_expire_advice, false),
    ("retire_advice", lua_extension_retire_advice, false),
    ("advice_subject", lua_extension_advice_subject, false),
    ("trigger_event", lua_extension_trigger_event, false),
    ("building_is_group", lua_extension_building_is_group, false),
    ("event_building_distance", lua_extension_building_distance, false),
    ("mysim_distance_to_closest_building", lua_extension_mysim_closest_building, false),
    ("mysim_distance_to_closest_landmark_or_reward", lua_extension_mysim_closest_special, false),
    ("mysim_local_school_grade", lua_extension_mysim_local_school_grade, false),
    ("mysim_local_hospital_grade", lua_extension_mysim_local_hospital_grade, false),
    ("mysim_dispatch_tool", lua_extension_mysim_dispatch_tool, false),
    ("event_disaster_distance", lua_extension_disaster_distance, false),
    ("random_chance", lua_extension_random_chance, false),
    ("nd_cancel", lua_extension_nd_cancel, false),
    ("reward_instance_count", lua_extension_reward_instance_count, false),
    ("unlock_reward_building", lua_extension_unlock_reward_building, false),
    ("get_reward_building_state", lua_extension_get_reward_building_state, false),
    ("is_tutorial", lua_extension_is_tutorial, false),
    ("_combine_guids", lua_extension_combine_guids, true),
    ("_dofile_from_resource", ::av_lib::lua_help::LuaHelp::lua_extension_dofile_from_resource, true),
    ("print", ::av_lib::lua_help::LuaHelp::lua_extension_print, true),
];

/// The list is built lazily: the first access runs [`global_init`]. The UI collector adds its own entries through this function afterwards.
pub fn with_g_lua_extensions<R>(f: impl FnOnce(&mut Vec<LuaExtensionEntry>) -> R) -> R {
    if !THREAD_STATE.with(|tls| Cell::get(&tls.g_lua_extensions_ready)) {
        // Both static initialisers run in order (64, then 95). Without the UI collector, the game table has no tool_plop_* or window_* entries, so every advisor text link that runs one of them does nothing.
        global_init();
        crate::advice_apiui::global_init();
    }
    THREAD_STATE.with(|tls| f(&mut tls.g_lua_extensions.borrow_mut()))
}

/// cLUAExtensionsCollector: no members (the constructor does not use `this`; the static init does not pass it).
pub struct LUAExtensionsCollector;

impl LUAExtensionsCollector {
    /// Pushes one entry into the global list for each entry of [`COLLECTOR_ENTRIES`], in order.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        THREAD_STATE.with(|tls| {
            let v = &tls.g_lua_extensions;
            let mut v = v.borrow_mut();
            for &(name, function, global) in &COLLECTOR_ENTRIES {
                v.push(LuaExtensionEntry { name, function, global });
            }
        });
        LUAExtensionsCollector
    }
}

/// Sets up the unit's header constants (the `k_zero/k_one/kColor` values and the percentage zero/one-hundred constants, which are constants here), resets the entry list to empty, and creates the collector. The list is per thread, and each call resets it to this state.
pub fn global_init() {
    THREAD_STATE.with(|tls| tls.g_lua_extensions_ready.set(true));
    THREAD_STATE.with(|tls| tls.g_lua_extensions.borrow_mut().clear());
    LUAExtensionsCollector::new();
}

#[cfg(test)]
mod tests_entries;
#[cfg(test)]
mod tests_float_constants;
#[cfg(test)]
mod tests_random_chance;
#[cfg(test)]
mod tests_reward_count;
