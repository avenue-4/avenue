//! The highway tool as the isolated-intersection code drives it, used directly as the concrete network tool.
//! [`IntersectionTool`] is that view. The real implementation is [`ConcreteIntersectionTool`], reached through the interface lookup (1) as with `concrete` in `network_lot.rs`. Tests substitute a double.

use av_iface::prelude::ctx;
#[cfg(test)]
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;

use crate::network_tool::{NetworkTool, PotentialIntersection, with_s_intersection_rules};

/// String group that holds the intersection strings.
pub const INTERSECTION_STRING_GROUP: u32 = 0x2a59_2fd1;
/// Text shown when the query string cannot be loaded.
pub const QUERY_STRING_MISSING: &str = "## Intersection query string missing ##";
/// Sound event posted after an intersection is confirmed and placed.
pub const SOUND_ID_INTERSECTION_PLACED: u32 = 0xea5e_c59f;
/// Quarter turn applied to a rule piece's rotation.
pub const QUARTER_TURN: f32 = -std::f32::consts::FRAC_PI_2;

/// The NetworkTool calls of the two intersection bodies, in the original's slots.
pub trait IntersectionTool {
    /// Initialises the tool (`init`).
    fn init(&self) -> bool;
    /// Shuts the tool down (`shutdown`).
    fn shutdown(&self) -> bool;
    /// Resets the tool (`reset`).
    fn reset(&self);
    /// Returns the cost of the solution (`get_cost_of_solution`).
    fn get_cost_of_solution(&self) -> u32;
    /// Runs the intersection rule's test for `rule` at the given cell with this tool.
    fn rule_test(&self, rule: u32, x: i32, z: i32) -> i32;
    /// Auto-completes the intersection rule for `rule` at the given cell with this tool.
    fn rule_do_auto_complete(&self, rule: u32, x: i32, z: i32);
    /// Inserts an isolated highway intersection at the given cell for the given rule.
    /// `build` is false when only checking and true when actually placing it.
    fn insert_isolated_highway_intersection(&self, x: i32, z: i32, rule: u32, build: bool) -> bool;
    /// The failure reason.
    fn failure_reason(&self) -> u32;
    /// Writes the explanation text for a failure reason code into `out`.
    fn get_failure_reason_string(&self, reason: i32, out: &mut EngineString);
}

/// The NetworkToolInterface* `GetNetworkTool` gives, used as the concrete NetworkTool.
pub struct ConcreteIntersectionTool(pub Rc<dyn NetworkToolInterface>);

impl ConcreteIntersectionTool {
    /// The tool the network manager hands out (`GetNetworkTool`'s NetworkTool face).
    pub fn from_tool(tool: Rc<av_iface::NetworkTool>) -> Self {
        Self(tool)
    }

    /// The `static_cast`<NetworkTool*> of the original: the tool's concrete face.
    fn with_concrete<R>(&self, f: impl FnOnce(&NetworkTool) -> R) -> R {
        let class = crate::network_tool::tool_class_of(&self.0).expect("a network tool of this crate");
        f(class.tool_base())
    }
}

impl IntersectionTool for ConcreteIntersectionTool {
    framework::delegate! { to self.0;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn reset(&self);
        fn get_cost_of_solution(&self) -> u32;
    }
    fn rule_test(&self, rule: u32, x: i32, z: i32) -> i32 {
        self.with_concrete(|t| {
            with_s_intersection_rules(|m| {
                m.get(&rule).expect("sIntersectionRules node (walked by the caller)").test(x, z, t)
            })
        })
    }
    fn rule_do_auto_complete(&self, rule: u32, x: i32, z: i32) {
        self.with_concrete(|t| {
            with_s_intersection_rules(|m| {
                m.get(&rule)
                    .expect("sIntersectionRules.find (the original uses the null node)")
                    .do_auto_complete(x, z, t);
            });
        });
    }
    fn insert_isolated_highway_intersection(&self, x: i32, z: i32, rule: u32, build: bool) -> bool {
        self.with_concrete(|t| t.insert_isolated_highway_intersection(x, z, rule, build))
    }
    fn failure_reason(&self) -> u32 {
        self.with_concrete(|t| t.failure_reason())
    }
    fn get_failure_reason_string(&self, reason: i32, out: &mut EngineString) {
        self.with_concrete(|t| t.get_failure_reason_string_by(reason, out));
    }
}

/// Builds the 3x3 rotation for a rule piece from its rotation and flip, using sin and cos of rot × -π/2 and a Y-axis rotation of the identity in f32.
/// Multiplying by 0.0 keeps the signs of zero. The flip negates m00 and m02 and makes m01 -0.0.
pub fn piece_rotation(rot: u8, flip: bool) -> Matrix3 {
    let (s, c) = framework::x86_libm::sincosf(f32::from(rot) * QUARTER_TURN);
    let zero = 0.0f32;
    let c0 = c * zero;
    let s0 = s * zero;
    let mut m00 = c - s0;
    let mut m02 = s + c0;
    let m10 = c0 - s0;
    let m12 = c0 + s0;
    let m20 = c0 - s;
    let m22 = s0 + c;
    let m01 = if flip { -0.0f32 } else { 0.0 };
    if flip {
        m00 = -m00;
        m02 = -m02;
    }
    let e = |x, y, z| Vector3 { x, y, z };
    Matrix3 { rows: [e(m00, m01, m02), e(m10, 1.0, m12), e(m20, 0.0, m22)] }
}

struct DialogApp(Rc<dyn ApplicationInterface>);
impl ::av_lib::utility::AppUtil for DialogApp {
    fn get_popup_dialogs_enabled(&self) -> bool {
        ::av_lib::utility::AppUtil::get_popup_dialogs_enabled(&*self.0)
    }
    fn hidden_pause_clock(&self, pause: bool) {
        ::av_lib::utility::AppUtil::hidden_pause_clock(&*self.0, pause);
    }
}

struct DialogSim(Rc<dyn SimulatorInterface>);
impl ::av_lib::utility::SimulatorPause for DialogSim {
    fn hidden_pause(&self) {
        ::av_lib::utility::SimulatorPause::hidden_pause(&*self.0);
    }
    fn hidden_resume(&self) {
        ::av_lib::utility::SimulatorPause::hidden_resume(&*self.0);
    }
}

/// A replacement for the confirmation dialog: takes the title and the text and answers yes or no.
#[cfg(test)]
type DialogDouble = Box<dyn Fn(&EngineString, &EngineString) -> bool>;

#[cfg(test)]
thread_local! {
    static DIALOG_DOUBLE: RefCell<Option<DialogDouble>> = const { RefCell::new(None) };
}

/// Test seam: answers the confirmation dialog instead of the UI.
#[cfg(test)]
pub(crate) fn install_dialog_double(f: Option<DialogDouble>) {
    DIALOG_DOUBLE.with(|d| *d.borrow_mut() = f);
}

/// Shows a generic confirmation dialog with the given title and text and default buttons, using the window manager and simulator services.
/// Returns whether the user confirmed.
fn generic_confirmation_dialog(title: &EngineString, text: &EngineString) -> bool {
    #[cfg(test)]
    if let Some(r) = DIALOG_DOUBLE.with(|d| d.borrow().as_ref().map(|f| f(title, text))) {
        return r;
    }
    let app = ctx().try_sc4().map(DialogApp);
    let sim = ctx().try_simulator().map(DialogSim);
    // Gets the UI script service used to create windows from scripts.
    let ui_script = ::av_lib::utility::ui_script_service();
    let wm = av_win::services::wm().expect("RZ::WM()");
    let util = ::av_lib::utility::UtilityServices {
        ui_script: ui_script.as_deref(),
        sim: sim.as_ref().map(|s| s as &dyn ::av_lib::utility::SimulatorPause),
        app: app.as_ref().map(|a| a as &dyn ::av_lib::utility::AppUtil),
        ..Default::default()
    };
    let svc = ::av_advisors::n_ui::DialogServices { util, wm: &wm };
    ::av_advisors::n_ui::generic_confirmation_dialog(&svc, title, text, None, None)
}

/// Gets a new highway tool from the network manager (`network_manager`), as the potential
/// intersections query asks it (a new highway tool, owned: the `Rc` clone takes the reference,
/// and its drop releases it). Null crashes the original on Init.
fn new_highway_tool() -> Rc<dyn IntersectionTool> {
    let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() (not tested for null)");
    let any = nm
        .get_network_tool(NetworkManager_eNetworkType(2), true)
        .expect("GetNetworkTool(2, true) (null: Init crashes)");
    Rc::new(ConcreteIntersectionTool::from_tool(any))
}

impl NetworkTool {
    /// Asks the user about potential intersections. The world cache is cleared first. For each potential intersection, a new highway tool is created and initialised, and the rules are tried in order.
    /// The first rule whose test at the cell returns 0 ends the walk and is inserted without building. If that insertion fails, or the city's total funds are below the rule's cost (signed comparison), nothing else happens.
    /// Otherwise the rule's named visual effect is created and, if it succeeds, placed at the first piece. Its position is (x + 0.5) × 16 + the piece's x offset, and (z + 0.5) × 16 + the piece's z offset. Its height is the terrain altitude at the cell coordinates, not the placed offsets. Rotation comes from [`piece_rotation`], scale is 1, counter 2, kind 5.
    /// A confirmation dialog with an empty title is then shown, containing the rule's localized message, or [`QUERY_STRING_MISSING`] if that message cannot be loaded.
    /// If confirmed, the intersection is inserted for real, the cost is withdrawn from funds, and the placed sound is posted when the sound service is available. The effect is stopped and released, then the tool is shut down and released.
    pub fn query_user_for_potential_intersections(&self) {
        self.query_user_for_potential_intersections_with(&new_highway_tool);
    }

    /// The body of [`Self::query_user_for_potential_intersections`] with the source of the highway tool.
    pub fn query_user_for_potential_intersections_with(&self, new_tool: &dyn Fn() -> Rc<dyn IntersectionTool>) {
        let list: Vec<PotentialIntersection> = self.potential_intersections.borrow().clone();
        self.world_cache.borrow_mut().clear();
        for p in list {
            let tool = new_tool();
            tool.init();
            let keys: Vec<u32> = with_s_intersection_rules(|m| m.iter().map(|(k, _)| *k).collect());
            for key in keys {
                let Some((fd0, id)) = with_s_intersection_rules(|m| m.get(&key).map(|r| (r.value_d0, r.id))) else {
                    continue;
                };
                if fd0 == 0 {
                    continue;
                }
                let (x, z) = (p.x, p.z);
                if tool.rule_test(key, x, z) != 0 {
                    continue;
                }
                self.query_user_for_rule(&*tool, key, id, fd0, x, z);
                break;
            }
            tool.shutdown();
            drop(tool);
        }
    }

    /// Handles a rule once its test has passed: the remaining placement and confirmation steps for that rule.
    fn query_user_for_rule(&self, tool: &dyn IntersectionTool, key: u32, id: u32, fd0: u32, x: i32, z: i32) {
        if !tool.insert_isolated_highway_intersection(x, z, id, false) {
            return;
        }
        let cost = tool.get_cost_of_solution();
        let city = ctx().city();
        let budget = city.get_budget_simulator().expect("spCity->GetBudgetSimulator() (not tested for null)");
        if budget.get_total_funds() < i64::from(cost) {
            return;
        }
        let (name, piece) = with_s_intersection_rules(|m| {
            let r = m.get(&key).expect("sIntersectionRules node");
            (r.name_bytes.clone(), r.pieces.first().copied())
        });
        let mut fx: Option<Rc<dyn VisualEffectInterface>> = None;
        if !name.is_empty() {
            let em = ctx().effects_manager();
            em.create_visual_effect_by_name(&String::from_utf8_lossy(&name), &mut fx);
            if let Some(fx) = &fx {
                let piece = piece.expect("cIntRule+0x8 pieces[0] (the original reads the empty vector's begin)");
                let (fx_, fz) = (x.to_f32_lossy(), z.to_f32_lossy());
                let terrain = self.terrain.borrow().clone().expect("cSC4NetworkTool+0x80 (terrain)");
                let y = terrain.get_altitude(fx_, fz);
                let pz = (fz + 0.5) * 16.0 + piece.offset_y;
                let px = (fx_ + 0.5) * 16.0 + piece.offset_x;
                let t = Transform {
                    generation: 2,
                    flags: 5,
                    rot: piece_rotation(piece.rotation, piece.flipped != 0),
                    trans_scale: [px, y, pz, 1.0],
                };
                fx.set_effect_transform(&t);
                fx.start(VisualEffectTransitionType(0));
            }
        }
        let title = EngineString::new();
        let mut text = EngineString::new();
        if !::av_lib::sl_string::load_string(&mut text, INTERSECTION_STRING_GROUP, fd0, None) {
            text = EngineString::from_str(QUERY_STRING_MISSING);
        }
        if generic_confirmation_dialog(&title, &text) {
            tool.insert_isolated_highway_intersection(x, z, id, true);
            budget.withdraw_funds(i64::from(cost));
            if let Some(ss) = ctx().try_ss() {
                ss.post_event_data(1, SOUND_ID_INTERSECTION_PLACED, 0, 0, 0);
            }
        }
        if let Some(fx) = fx {
            fx.stop(VisualEffectTransitionType(0));
        }
    }
}

/// Test doubles shared by the `QueryUserForPotentialIntersections` and intx-tool `OnMouseMove` tests.
#[cfg(test)]
pub(crate) mod doubles;

#[cfg(test)]
mod tests_query_user_for_intersections;
