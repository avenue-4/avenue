//! The mayor's limo, the player-driven vehicle: a vehicle plus three tunable values (property 0xec15654a). Holding drive command 7 past 1000 spends §50 on camera effects in the 3D view and drops a transient aura effect.
//! The struct, the class trait and the bodies operating on `this` follow the other vehicle leaves; the object is created by the COM director.
//! Destruction only runs the vehicle's teardown; the fields drop themselves.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;

use crate::helicopter::HeliPlayerDrive;
use crate::traffic_automata::TrafficAutomaton;
use crate::vehicle::{Vehicle, VehicleClass};
use framework::cast::*;

/// The class ID of the mayor's limo is 0x4c0dd224.
pub const CLSID_MAYOR_LIMO: u32 = 0x4c0d_d224;
/// The stream version written and required on read is 1.
const STREAM_VERSION: u16 = 1;
/// The property ID holding the limo's tuning values, read on init.
pub const PROP_MAYOR_LIMO_TUNING: u32 = 0xec15_654a;
/// Command 7 must be held longer than this time before the drive-command translation acts.
const COMMAND_THRESHOLD: f32 = 1000.0;
/// The money spent, and the funds needed (`cmpq $0x33`: at least 51).
const LIMO_COST: i64 = 50;
const LIMO_MIN_FUNDS: i64 = 0x33;
/// The aura effect's two parameters: 48.0 and 10.0.
const AURA_A: f32 = 48.0;
const AURA_B: f32 = 10.0;
/// Offset of command 7's held time within the player-drive automaton state; it is reset to zero after the translation.
const STATE_CMD7_TIME: usize = 0xc4;
/// Offset of command 7's key byte in the player-drive state; it is cleared when the funds check fails and key effects are stopped.
const STATE_CMD7_KEY_BYTE: usize = 0x238;

// ---- seams ----------------------------------------------------------------------------------

/// The base vehicle's player-drive command translation runs first on the same state.
fn vehicle_translate_player_drive_commands(this: &dyn MayorLimoClass, s: &mut dyn HeliPlayerDrive, dt: f32) -> bool {
    crate::vehicle::Vehicle::translate_player_drive_commands(this.as_vehicle_class(), s, dt)
}
/// The vehicle wrapper does not provide this handler, so the limo calls the automaton's base handler directly.
fn vehicle_handle_player_drive_command(this: &dyn MayorLimoClass, cmd: Automaton_ePlayerDriveCommand, b: bool) -> bool {
    crate::automata::Automaton::handle_player_drive_command(this.as_class(), cmd, b)
}
/// Reads a float vector property from a property holder: if the property is absent, returns false; otherwise copies its float values into the output (resized to the count) and returns true. Shrinking capacity afterwards does not change the result.
/// The helper is not shared; each crate keeps its own copy.
fn get_property_value_floats(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let n = var.get_count() as usize;
    *out = var.float32_values();
    out.resize(n, 0.0);
    true
}

/// Fetches the 3D view window. The translation calls its set-cost-indicator, set-cursor-text-position and clear-cost-indicator operations.
fn view3d() -> Option<Rc<dyn av_iface::View3DWinInterface>> {
    ctx().try_view3d()
}

// ---- the class --------------------------------------------------------------------------------

/// MayorLimo (sizeof 0x430): the Vehicle base and the three tunables.
pub struct MayorLimo {
    /// The base vehicle. It ends before `tuning_cost`, which is the first member after it,
    /// and the base is padded out to that point.
    pub vehicle: Vehicle,
    /// An int. Init stores the truncated conversion of the property's first float; 50 at first.
    pub tuning_cost: Cell<i32>,
    /// The second float; 48.0 at first.
    pub tuning_aura_a: Cell<f32>,
    /// The third float; 10.0 at first.
    pub tuning_aura_b: Cell<f32>,
}

/// The slots MayorLimo calls on `this` beyond `VehicleClass`.
pub trait MayorLimoClass: VehicleClass {
    /// The embedded class.
    fn limo(&self) -> &MayorLimo;
    /// The object as this trait.
    fn as_limo_class(&self) -> &dyn MayorLimoClass;
}

impl MayorLimo {
    /// Wraps a vehicle built by the caller (no owner, zero key) and sets default tuning: 50, 48.0 and 10.0.
    pub fn new(vehicle: Vehicle) -> Self {
        MayorLimo {
            vehicle,
            tuning_cost: Cell::new(50),
            tuning_aura_a: Cell::new(f32::from_bits(0x4240_0000)),
            tuning_aura_b: Cell::new(f32::from_bits(0x4120_0000)),
        }
    }

    /// Returns the limo's class ID, 0x4c0dd224.
    pub fn get_gzclsid() -> u32 {
        CLSID_MAYOR_LIMO
    }

    /// Initialises the vehicle base (its result is ignored), then reads the tuning property from the occupant's property holder and applies it via `apply_tuning`; always returns true.
    pub fn init(this: &dyn MayorLimoClass) -> bool {
        Vehicle::init(this.as_vehicle_class());
        let holder = this.as_occupant().and_then(|o| o.as_property_holder()).expect("cSC4Occupant::AsPropertyHolder");
        let mut v: Vec<f32> = Vec::new();
        get_property_value_floats(&*holder, PROP_MAYOR_LIMO_TUNING, &mut v);
        this.limo().apply_tuning(&v);
        true
    }

    /// If the tuning list is non-empty, its first value (truncated to an integer) sets the first tunable. If it has at least two values, the second sets the second tunable; if at least three, the third sets the third. Values are otherwise copied unchanged.
    pub fn apply_tuning(&self, v: &[f32]) {
        let n = v.len().trunc::<u32>();
        if n == 0 {
            return;
        }
        self.tuning_cost.set(crate::getaway_van::cvttss2si(v[0]));
        if n == 1 {
            return;
        }
        self.tuning_aura_a.set(v[1]);
        if n >= 3 {
            self.tuning_aura_b.set(v[2]);
        }
    }

    /// Shutdown delegates to the vehicle base's shutdown.
    pub fn shutdown(this: &dyn MayorLimoClass) -> bool {
        Vehicle::shutdown(this.as_vehicle_class())
    }

    /// Handles a player drive command by delegating to the vehicle base.
    pub fn handle_player_drive_command(
        this: &dyn MayorLimoClass,
        cmd: Automaton_ePlayerDriveCommand,
        pressed: bool,
    ) -> bool {
        vehicle_handle_player_drive_command(this, cmd, pressed)
    }

    /// On state exit, delegates to the traffic automaton base's exit handling.
    pub fn handle_exit_state(this: &dyn MayorLimoClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        TrafficAutomaton::handle_exit_state(this.as_traffic_class(), s)
    }

    /// Translates player drive commands. First runs the vehicle base translation (its result is ignored).
    /// If command 7's held time exceeds 1000: when the budget simulator has at least 51 in funds, it withdraws 50 and, if the 3D view exists, sets the cost indicator to 50, places the cursor text at the position, and clears the indicator with flag 1. Otherwise it stops key effects and clears the key byte.
    /// Then, if an aura simulator exists, it adds a transient aura effect at (x, z) with parameters 48.0 and 10.0, and the timer is reset to zero. Always returns true.
    /// The tunable values are not used here; constants are passed instead. The state is the whole player-drive automaton state, since the key byte lies outside the command block exposed by the vehicle wrapper.
    pub fn translate_player_drive_commands(this: &dyn MayorLimoClass, s: &mut dyn HeliPlayerDrive, dt: f32) -> bool {
        vehicle_translate_player_drive_commands(this, s, dt);
        limo_after_base(&LimoHost { this, s: RefCell::new(s) })
    }

    /// Writes version 1, then returns the vehicle base's write result.
    pub fn write(this: &dyn MayorLimoClass, os: &dyn OStream) -> bool {
        os.set_uint16(STREAM_VERSION);
        Vehicle::write(this.as_vehicle_class(), os)
    }

    /// Returns false unless the stream version is 1; otherwise returns the vehicle base's read result.
    pub fn read(this: &dyn MayorLimoClass, is: &dyn IStream) -> bool {
        let mut v = 0u16;
        is.get_uint16(&mut v);
        if v != STREAM_VERSION {
            return false;
        }
        Vehicle::read(this.as_vehicle_class(), is)
    }
}

/// What the translation touches beyond the base call, abstracted so it can be driven with test doubles.
pub(crate) trait LimoDriveHost {
    /// The stored time for command 7, kept in the state.
    fn cmd7(&self) -> f32;
    fn set_cmd7(&self, v: f32);
    /// Reads the total funds from the budget simulator (None without it).
    fn total_funds(&self) -> Option<i64>;
    /// Withdraws funds through the budget simulator.
    fn withdraw(&self, n: i64);
    /// `SL::spView3D` set.
    fn has_view(&self) -> bool;
    fn view_150(&self, a: i32);
    fn view_190(&self, p: &Vector3);
    fn view_160(&self, a: i32);
    /// Stops the automaton's key effects.
    fn stop_key_effects(&self);
    /// Sets the state's stored value to 0.
    fn clear_238(&self);
    /// The position.
    fn pos(&self) -> Vector3;
    /// Adds a transient aura effect through the aura simulator.
    /// Returns false and calls nothing when there is no aura simulator.
    fn add_aura(&self, x: f32, z: f32, a: f32, b: f32) -> bool;
}

/// The part of the translation after the base call; see [`MayorLimo::translate_player_drive_commands`]. The funds check uses a signed comparison.
pub(crate) fn limo_after_base<H: LimoDriveHost>(h: &H) -> bool {
    if !(h.cmd7() > COMMAND_THRESHOLD) {
        return true;
    }
    match h.total_funds() {
        Some(f) if f >= LIMO_MIN_FUNDS => {
            h.withdraw(LIMO_COST);
            if h.has_view() {
                h.view_150(LIMO_COST.trunc::<i32>());
                h.view_190(&h.pos());
                h.view_160(1);
            }
        }
        _ => {
            h.stop_key_effects();
            h.clear_238();
        }
    }
    let p = h.pos();
    h.add_aura(p.x, p.z, AURA_A, AURA_B);
    h.set_cmd7(0.0);
    true
}

/// [`LimoDriveHost`] over the real object and its player-drive state.
struct LimoHost<'a, 'b> {
    this: &'a dyn MayorLimoClass,
    s: RefCell<&'b mut dyn HeliPlayerDrive>,
}

impl LimoDriveHost for LimoHost<'_, '_> {
    fn cmd7(&self) -> f32 {
        self.s.borrow().f32_at(STATE_CMD7_TIME)
    }
    fn set_cmd7(&self, v: f32) {
        self.s.borrow_mut().set_f32_at(STATE_CMD7_TIME, v);
    }
    fn total_funds(&self) -> Option<i64> {
        ctx().try_budget_sim().map(|b| b.get_total_funds())
    }
    fn withdraw(&self, n: i64) {
        ctx().budget_sim().withdraw_funds(n);
    }
    fn has_view(&self) -> bool {
        view3d().is_some()
    }
    fn view_150(&self, a: i32) {
        view3d().expect("spView3D").set_cost_indicator(a.cast_unsigned());
    }
    fn view_190(&self, p: &Vector3) {
        view3d().expect("spView3D").set_cursor_text_position3_d(p);
    }
    fn view_160(&self, a: i32) {
        view3d().expect("spView3D").clear_cost_indicator(a != 0);
    }
    fn stop_key_effects(&self) {
        self.this.automaton().stop_key_effects(self.this.as_class());
    }
    fn clear_238(&self) {
        self.s.borrow_mut().set_u8_at(STATE_CMD7_KEY_BYTE, 0);
    }
    fn pos(&self) -> Vector3 {
        self.this.automaton().position.get()
    }
    fn add_aura(&self, x: f32, z: f32, a: f32, b: f32) -> bool {
        let Some(aura) = ctx().try_aura_sim() else { return false };
        aura.add_transient_effect(x, z, a, b);
        true
    }
}
