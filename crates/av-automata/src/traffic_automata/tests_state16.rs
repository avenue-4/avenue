//! Covers the enter and exit handlers for state 16 (player drive), which run on the vehicle leaf and reach the vehicle manager through the city handle.
use super::*;
use crate::automata::AutomataStatePlayerDrive;
use crate::automata_leaves::SC4VehicleCom;
use crate::vehicle::VehicleManager;
use av_iface::prelude::ctx;
use av_iface::{AutomataManagerInterface, CityInterface, NetworkOccupantInterface, VisualEffectInterface};
use av_iface::{
    FakeCityInterface, FakeNetworkOccupantInterface, FakeTerrainMapInterface, FakeVisualEffectInterface, Object,
};
use std::cell::Cell;

/// City double that serves the vehicle manager.
struct City {
    vm: Rc<dyn AutomataManagerInterface>,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn get_vehicle_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        Some(self.vm.clone())
    }
}

/// Terrain map double with a 16-unit cell width.
struct TerrainMap;
impl Object for TerrainMap {}
impl FakeTerrainMapInterface for TerrainMap {
    fn cell_width(&self) -> f32 {
        16.0
    }
}

/// Network occupant double with programmable flag answers; counts each flag query.
#[derive(Default)]
struct NetOcc {
    any_flag: Cell<bool>,
    flag: Cell<bool>,
    any_calls: Cell<u32>,
    flag_calls: Cell<u32>,
}
impl Object for NetOcc {}
impl FakeNetworkOccupantInterface for NetOcc {
    fn has_any_network_flag(&self, _flag: u32) -> bool {
        self.any_calls.set(self.any_calls.get() + 1);
        self.any_flag.get()
    }
    fn has_network_flag(&self, _flag: u32) -> bool {
        self.flag_calls.set(self.flag_calls.get() + 1);
        self.flag.get()
    }
}

/// Visual effect double counting `stop`.
#[derive(Default)]
struct Effect {
    stops: Cell<u32>,
}
impl Object for Effect {}
impl FakeVisualEffectInterface for Effect {
    fn stop(&self, _transition_type: av_iface::VisualEffectTransitionType) {
        self.stops.set(self.stops.get() + 1);
    }
}

fn state(id: u64) -> Rc<RefCell<av_iface::tAutomataState>> {
    let mut s = AutomataStatePlayerDrive::default();
    s.base.qword_8 = id;
    s.command_press_times = [0.5; 13];
    s.speed_flag = 1;
    Rc::new(RefCell::new(s))
}
fn pd(st: &RefCell<av_iface::tAutomataState>) -> std::cell::RefMut<'_, AutomataStatePlayerDrive> {
    pd_mut(st)
}
/// `HandleExitState` with automata flag 1 (no `SnapToPath`).
fn exit(v: &Rc<SC4VehicleCom>, st: &Rc<RefCell<av_iface::tAutomataState>>) {
    v.set_automata_flag(1, true);
    TrafficAutomaton::handle_exit_state(&**v, Some(st));
}
fn setup() -> (Rc<SC4VehicleCom>, Rc<VehicleManager>) {
    let vm = VehicleManager::create();
    ctx().set_city(Some(Rc::new(City { vm: vm.clone() as Rc<dyn AutomataManagerInterface> }) as Rc<dyn CityInterface>));
    // DynamicParticleSystem's ctor reads SL::spTerrainMap->CellWidth.
    ctx().set_terrain_map(Some(Rc::new(TerrainMap) as Rc<dyn av_iface::TerrainMapInterface>));
    let v = SC4VehicleCom::new();
    v.c.base.base.position.set(Vector3 { x: 10.0, y: 2.0, z: 30.0 });
    (v, vm)
}

/// Entering state 16: the type-5 effect on the manager, with the occupant, the
/// particle system and its particle at the position, flag 64 off, the deques
/// cleared; a network with 0x403c1004 and 0x80000 goes into the network slot with a
/// field set to 0 and another field = `kDriveCommand_INACTIVE`.
#[test]
fn enter_state16_creates_effect_particle_and_takes_network() {
    let (v, vm) = setup();
    let net = Rc::new(NetOcc::default());
    net.any_flag.set(true);
    net.flag.set(true);
    *v.c.base.network_occupant.borrow_mut() = Some(net.clone() as Rc<dyn NetworkOccupantInterface>);
    v.c.base.lookahead.borrow_mut().push_back(LookaheadNode::default());
    v.set_automata_flag(64, true);
    let st = state(16);
    TrafficAutomaton::handle_enter_state(&*v, Some(&st));
    assert!(!v.check_automata_flag(64));
    assert!(v.c.base.lookahead.borrow().is_empty());
    assert!(v.c.base.route_info.borrow().is_empty());
    {
        let p = pd(&st);
        let e = p.traffic_effect.as_ref().expect("+0x78 effect");
        assert_eq!(vm.traffic.effects.borrow().effects.len(), 1);
        assert!(Rc::ptr_eq(e, &vm.traffic.effects.borrow().effects[0]));
        assert_eq!(e.borrow().radius, 5);
        assert_eq!(e.borrow().time, u32::MAX);
        assert!(e.borrow().occupant.is_some());
        assert!(p.particle_system.is_some());
        let part = p.particle.as_ref().expect("+0x90 particle");
        let obj = part.borrow().object;
        // SAFETY: the particle's rigid body lives in the system's simulator.
        let o = unsafe { &*obj };
        assert_eq!((o.pos, o.z, o.half_size, o.half_height), ([10.0, 30.0], 2.0, [1.0, 1.0], 1.0));
        assert_eq!(o.inv_mass.to_bits(), 0x33d6_bf95);
        assert!(Rc::ptr_eq(p.network.as_ref().unwrap(), &(net.clone() as Rc<dyn NetworkOccupantInterface>)));
        // Here the speed flag is 0 and the companion field is -1. The shared default enter handler, which runs afterwards, leaves the speed flag at 0 and sets the companion field to 0.
        assert_eq!(p.speed_flag, 0);
        assert_eq!(p.command_press_times[4], 0.0);
    }
    assert_eq!(net.any_calls.get(), 1);
    assert_eq!(net.flag_calls.get(), 1);

    // Exiting: effects stopped (gone from the manager), damage effect stopped, particle and
    // system released.
    let fx = Rc::new(Effect::default());
    pd(&st).damage_effect = Some(fx.clone() as Rc<dyn VisualEffectInterface>);
    v.set_automata_flag(1, true);
    TrafficAutomaton::handle_exit_state(&*v, Some(&st));
    assert!(vm.traffic.effects.borrow().effects.is_empty());
    assert_eq!(fx.stops.get(), 1);
    let p = pd(&st);
    assert!(
        p.traffic_effect.is_none() && p.particle_system.is_none() && p.particle.is_none() && p.damage_effect.is_none()
    );
    assert!(::av_effects::dynamic_particle_effect::dynamic_system().is_none());
}

/// A network without 0x80000 is not taken (the network slot keeps the old one); without 0x403c1004
/// the second flag is not asked. No network: the network slot is untouched.
#[test]
fn enter_state16_network_flags() {
    let (v, _vm) = setup();
    let old = Rc::new(NetOcc::default());
    let net = Rc::new(NetOcc::default());
    net.any_flag.set(true);
    net.flag.set(false);
    *v.c.base.network_occupant.borrow_mut() = Some(net.clone() as Rc<dyn NetworkOccupantInterface>);
    let is_old = |st: &Rc<RefCell<av_iface::tAutomataState>>| {
        pd(st).network.as_ref().is_some_and(|o| Rc::as_ptr(o).cast::<()>() == Rc::as_ptr(&old).cast::<()>())
    };
    let st = state(16);
    pd(&st).network = Some(old.clone() as Rc<dyn NetworkOccupantInterface>);
    TrafficAutomaton::handle_enter_state(&*v, Some(&st));
    assert!(is_old(&st));
    assert_eq!(net.flag_calls.get(), 1);
    exit(&v, &st);

    net.any_flag.set(false);
    net.flag.set(true);
    let st = state(16);
    pd(&st).network = Some(old.clone() as Rc<dyn NetworkOccupantInterface>);
    TrafficAutomaton::handle_enter_state(&*v, Some(&st));
    assert!(is_old(&st));
    assert_eq!(net.any_calls.get(), 2);
    assert_eq!(net.flag_calls.get(), 1);
    exit(&v, &st);

    *v.c.base.network_occupant.borrow_mut() = None;
    let st = state(16);
    TrafficAutomaton::handle_enter_state(&*v, Some(&st));
    assert!(pd(&st).network.is_none());
    exit(&v, &st);
}

/// Exiting state 16 without flag 1 clears flag 0x2000 (and snaps to the path); the accident
/// is stopped on the manager too.
#[test]
fn exit_state16_clears_flag_and_stops_accident() {
    let (v, vm) = setup();
    let st = state(16);
    TrafficAutomaton::handle_enter_state(&*v, Some(&st));
    let acc = vm.traffic.effects.borrow_mut().create_effect(1, 2, 3, None);
    pd(&st).accident = Some(acc);
    assert_eq!(vm.traffic.effects.borrow().effects.len(), 2);
    v.set_automata_flag(1, false);
    v.set_automata_flag(0x2000, true);
    // SnapToPath gives up at once at kUninit3DVector.
    let k = crate::automata::K_UNINIT_3D_VECTOR;
    v.c.base.base.position.set(Vector3 { x: k[0], y: k[1], z: k[2] });
    TrafficAutomaton::handle_exit_state(&*v, Some(&st));
    assert!(!v.check_automata_flag(0x2000));
    assert!(vm.traffic.effects.borrow().effects.is_empty());
    assert!(pd(&st).accident.is_none());
}
