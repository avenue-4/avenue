//! The coordinator's lifecycle, COM interface and helpers, plus the two occupant filters it uses to walk the city. `Init`, `DoMessage`, `SetOccupantAnimation`, `UpdateAnimatableOccupants` and the rest are its main operations.

use av_iface::prelude::ctx;
use framework::libcxx::ByCreation;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Model classes recognised by both occupant filters.
pub const ANIMATABLE_MODEL_IDS: [u32; 2] = [0xea12_3be1, 0xaa12_3bf9];
/// The property both filters reject (`HasProperty(0x4a70d491)`, 1248908433).
pub const K_NOT_ANIMATABLE_PROPERTY: u32 = 0x4a70_d491;
/// Occupant flag the visible filter asks first (`IsFlagSet(4)`).
pub const K_OCCUPANT_FLAG_VISIBLE: u32 = 4;

/// Tests whether the occupant's model class is one of the given classes.
fn has_occupant_model_class(o: &dyn OccupantInterface, classes: &[u32]) -> bool {
    ::av_networks::model_maker_utility::has_occupant_model_class(o, classes)
}

/// The tail both filters share: the holder (not null-checked by the original) must not have
/// the property.
fn lacks_not_animatable_property(o: &dyn OccupantInterface) -> bool {
    let holder = o.as_property_holder().expect("cISC4Occupant::AsPropertyHolder is dereferenced unchecked");
    !holder.has_property(K_NOT_ANIMATABLE_PROPERTY)
}

/// AnimatableOccupantFilter (an OccupantFilter).
#[derive(Debug, Default)]
pub struct AnimatableOccupantFilter;

impl AnimatableOccupantFilter {
    /// Included when the occupant has one of the two model classes and does not have the property.
    pub fn is_occupant_included(&self, o: &Rc<dyn OccupantInterface>) -> bool {
        has_occupant_model_class(&**o, &ANIMATABLE_MODEL_IDS) && lacks_not_animatable_property(&**o)
    }
}

// No cleanup beyond the base filter; the struct's drop covers it.

/// VisibleAnimatableOccupantFilter (an OccupantFilter).
#[derive(Debug, Default)]
pub struct VisibleAnimatableOccupantFilter;

impl VisibleAnimatableOccupantFilter {
    /// Requires flag 4 to be set first, then applies the animatable test.
    pub fn is_occupant_included(&self, o: &Rc<dyn OccupantInterface>) -> bool {
        o.is_flag_set(K_OCCUPANT_FLAG_VISIBLE)
            && has_occupant_model_class(&**o, &ANIMATABLE_MODEL_IDS)
            && lacks_not_animatable_property(&**o)
    }
}

// No cleanup beyond the base filter; the struct's drop covers it.

/// The five messages the coordinator listens to (Init registers them, Shutdown removes them, in
/// this order: -1979208192, 1784665085, 589021073, -1497917934, -1497917950).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const COORDINATOR_MESSAGES: [u32; 5] =
    [-1979208192i32 as u32, 1784665085, 589021073, -1497917934i32 as u32, -1497917950i32 as u32];
/// The tick manager priority `AddToTickManager` uses (192).
pub const ANIMATION_TICK_PRIORITY: u32 = 192;
/// The occupant flag `AddToTickManager` sets/clears (32).
pub const K_OCCUPANT_FLAG_TICKING: u32 = 32;
/// The property `RequiresFundingToAnimate` reads (-1973450525).
pub const PROP_FUNDING_TO_ANIMATE: u32 = 0x8a5f_88e3;

/// The key of an occupant in a cell's occupant set. The game keys the set by occupant pointer, so
/// its walk order follows heap addresses and differs between platforms; the port orders the
/// occupants by creation serial instead, so every platform ticks them in the same order.
pub fn occupant_key(occ: &Rc<dyn OccupantInterface>) -> ByCreation<Rc<dyn OccupantInterface>> {
    ByCreation(occ.clone(), occ.creation_serial())
}

/// The occupants of one cell, walked oldest first (creation order).
pub type OccupantSet = BTreeSet<ByCreation<Rc<dyn OccupantInterface>>>;

/// The property `ShouldAnimate` checks before asking the power simulator (-363621395).
pub const PROP_REQUIRES_POWER_TO_ANIMATE: u32 = 0xea53_93ed;

/// Reads the byte at offset 0xf16 of the preferences block. Returns None when no preferences exist.
fn preferences_f16() -> Option<u8> {
    ctx().try_preferences().map(|p| p.u8_at(0xf16))
}

/// The view utilities service the coordinator reads, dereferenced without a null check.
fn view_utilities() -> Rc<dyn ViewUtilitiesInterface> {
    ctx().view_utilities()
}

/// The zoom of the view utilities.
fn view_zoom(vu: &Rc<dyn ViewUtilitiesInterface>) -> i32 {
    crate::view_utilities::with_view_utilities(vu, |v| v.zoom)
}

/// The view utilities' rect, a rect of floats, held as four consecutive values.
fn view_rect(vu: &Rc<dyn ViewUtilitiesInterface>) -> GridRect<f32> {
    crate::view_utilities::with_view_utilities(vu, |v| GridRect {
        x1: v.visible_terrain_metrics[4],
        y1: v.visible_terrain_metrics[5],
        x2: v.visible_terrain_max_x,
        y2: v.visible_terrain_max_z,
    })
}

/// `SL::ATM()` as the AnimationTickManagerInterface.
fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    ::av_lib::sl_accessor::atm_typed()
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Plain-data state grouped so the Send + Sync bound can be verified at compile time.
/// Fields excluded: all `Rc`/`Weak` handles and the `occupant_sets` `Vec` (they are `!Send`).
#[derive(Clone, Copy, Debug)]
struct AnimationCoordinatorState {
    initialized: bool,
    /// Current zoom level.
    zoom: i32,
    /// Minimum zoom for animation.
    min_animation_zoom: i32,
    /// The rect of occupant-set cells that is visible.
    visible_rect: GridRect<i32>,
    /// The side length of the occupant-set grid.
    grid_size: i32,
    occupant_count: i32,
    /// Nonzero when animations run.
    animations_enabled: u8,
    /// Offset +0x84 in the original struct; no ported function reads it.
    #[allow(dead_code)]
    f84: u32,
}

impl Default for AnimationCoordinatorState {
    fn default() -> Self {
        Self {
            initialized: false,
            zoom: 4,
            min_animation_zoom: 2,
            visible_rect: GridRect::default(),
            grid_size: 0,
            occupant_count: 0,
            animations_enabled: 1,
            f84: 0,
        }
    }
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<AnimationCoordinatorState>();
};

/// Teardown runs `Shutdown`, then the occupant sets and the seven references, from the lot
/// manager back to the tick manager, are released. In this port the fields drop with the struct.
/// `Shutdown` cannot run from `Drop`, because the message server holds a strong `TargetRef` while
/// registered, so the last Rc is only dropped after `Shutdown` has removed the notifications.
pub struct AnimationCoordinator {
    /// Self handle: Init/Shutdown (interface methods the game calls through `&dyn`) hand `this` to
    /// the message server as the notification target, and no `Rc` reaches them.
    me: Weak<AnimationCoordinator>,
    /// All plain-data state; `Copy` so a snapshot can be taken with `*self.st.borrow()`.
    /// Never hold the borrow across calls to `self.*`, external service methods, or `ms2.message_send`,
    /// because those may re-enter `do_message`, which writes this cell.
    st: RefCell<AnimationCoordinatorState>,
    /// The animation tick manager, obtained from the service locator.
    pub tick_manager: RefCell<Option<Rc<dyn AnimationTickManagerInterface>>>,
    /// The occupant manager, obtained from the service locator.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    pub animatable_filter: RefCell<Option<Rc<AnimatableOccupantFilter>>>,
    pub visible_filter: RefCell<Option<Rc<VisibleAnimatableOccupantFilter>>>,
    /// The power simulator, obtained from the service locator.
    pub power_sim: RefCell<Option<Rc<dyn PowerSimulatorInterface>>>,
    /// The budget simulator, obtained from the service locator.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// The lot manager, obtained from the service locator.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The occupant sets, a grid of `grid_size` x `grid_size`.
    pub occupant_sets: RefCell<Vec<Vec<OccupantSet>>>,
}

impl AnimationCoordinator {
    /// Everything starts at zero except `zoom`, which is 4, `min_animation_zoom`, which is 2
    /// (set together), and `animations_enabled`, which is 1.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| AnimationCoordinator {
            me: me.clone(),
            st: RefCell::new(AnimationCoordinatorState::default()),
            tick_manager: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            animatable_filter: RefCell::new(None),
            visible_filter: RefCell::new(None),
            power_sim: RefCell::new(None),
            budget_sim: RefCell::new(None),
            lot_manager: RefCell::new(None),
            occupant_sets: RefCell::new(Vec::new()),
        })
    }

    /// Whether Init has run.
    pub fn is_initialized(&self) -> bool {
        self.st.borrow().initialized
    }

    /// Sets whether Init has run. Called from Init, from another sheet's, and from tests.
    pub fn set_initialized(&self, v: bool) {
        self.st.borrow_mut().initialized = v;
    }

    fn as_target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4AnimationCoordinator used after its last Rc")
    }

    /// Returns true if not initialized. Otherwise removes the five notifications when the message
    /// server exists, releases the services and filters in the order `lot_manager`, `budget_sim`,
    /// `power_sim`, `occupant_manager`, `tick_manager`, `visible_filter`, `animatable_filter`,
    /// destroys the occupant sets from the back, and clears `initialized`.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        if let Some(ms2) = ms2() {
            let me = self.as_target();
            for m in COORDINATOR_MESSAGES {
                ms2.remove_notification(&me, m);
            }
        }
        drop(self.lot_manager.borrow_mut().take());
        drop(self.budget_sim.borrow_mut().take());
        drop(self.power_sim.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        drop(self.tick_manager.borrow_mut().take());
        drop(self.visible_filter.borrow_mut().take());
        drop(self.animatable_filter.borrow_mut().take());
        {
            let mut sets = self.occupant_sets.borrow_mut();
            while let Some(v) = sets.pop() {
                drop(v);
            }
        }
        self.st.borrow_mut().initialized = false;
        true
    }

    /// Maps a float rect to occupant-set cells: each coordinate is multiplied by 1/256 and truncated. x1/y1 are clamped at 0 and x2/y2 at `grid - 1`. x1/y1 are not clamped from above, and x2/y2 are not clamped from below.
    pub fn rect_to_occupant_set_rect(&self, r: &GridRect<f32>, out: &mut GridRect<i32>) {
        let x1 = cvttss2si(r.x1 * 0.00390625f32);
        out.x1 = x1;
        let y1 = cvttss2si(r.y1 * 0.00390625f32);
        out.y1 = y1;
        let x2 = cvttss2si(r.x2 * 0.00390625f32);
        out.x2 = x2;
        let y2 = cvttss2si(0.00390625f32 * r.y2);
        out.y2 = y2;
        let n = self.st.borrow().grid_size;
        if x1 < 0 {
            out.x1 = 0;
        }
        if y1 < 0 {
            out.y1 = 0;
        }
        if n <= x2 {
            out.x2 = n.wrapping_sub(1);
        }
        if n > y2 {
            return;
        }
        out.y2 = n.wrapping_sub(1);
    }

    /// Gets an occupant's set cell from its position (`GetPosition`): x and z are multiplied by 1/256 and floored, then clamped to [0, grid - 1].
    pub fn get_occupant_set_cell(&self, occ: &dyn OccupantInterface, x: &mut i32, z: &mut i32) {
        let mut p = [0f32; 3];
        occ.get_position(&mut p);
        *x = ::av_lib::occupant::magic_floor(p[0] * 0.00390625f32);
        *z = ::av_lib::occupant::magic_floor(0.00390625f32 * p[2]);
        let n = self.st.borrow().grid_size;
        if *x < 0 {
            *x = 0;
        } else if *x >= n {
            *x = n.wrapping_sub(1);
        }
        if *z < 0 {
            *z = 0;
        } else if *z >= n {
            *z = n.wrapping_sub(1);
        }
    }

    /// Adds the occupant, as a message target, to the tick manager at priority 192 and sets flag 32. Or removes it and clears flag 32. The tick manager is not null-checked.
    pub fn add_to_tick_manager(&self, occ: &Rc<dyn OccupantInterface>, add: bool) {
        let Some(target) = framework::object::role::<dyn MessageTarget2Interface, _>(occ) else { return };
        let tm =
            self.tick_manager.borrow().clone().expect("cSC4AnimationCoordinator +0x10 null (the original crashes)");
        if add {
            tm.add_tickable_object(Some(&target), ANIMATION_TICK_PRIORITY);
            occ.set_flag(K_OCCUPANT_FLAG_TICKING);
        } else {
            tm.remove_tickable_object(Some(&target), ANIMATION_TICK_PRIORITY);
            occ.clear_flag(K_OCCUPANT_FLAG_TICKING);
        }
    }

    /// Like `rect_to_occupant_set_rect`, but each integer cell coordinate is converted to float and multiplied by 0.0625 (1/16) first.
    pub fn city_cell_rect_to_occupant_set_rect(&self, r: &GridRect<i32>, out: &mut GridRect<i32>) {
        let x1 = cvttss2si(r.x1.to_f32_lossy() * 0.0625f32);
        out.x1 = x1;
        let y1 = cvttss2si(r.y1.to_f32_lossy() * 0.0625f32);
        out.y1 = y1;
        let x2 = cvttss2si(r.x2.to_f32_lossy() * 0.0625f32);
        out.x2 = x2;
        let y2 = cvttss2si(r.y2.to_f32_lossy() * 0.0625f32);
        out.y2 = y2;
        let n = self.st.borrow().grid_size;
        if x1 < 0 {
            out.x1 = 0;
        }
        if y1 < 0 {
            out.y1 = 0;
        }
        if n <= x2 {
            out.x2 = n.wrapping_sub(1);
        }
        if n > y2 {
            return;
        }
        out.y2 = n.wrapping_sub(1);
    }

    /// Lists the cells of `a` outside `b` (x outer, y inner), then the cells of `b` outside `a`.
    pub fn get_cell_rect_differences(out: &mut Vec<GridPoint<i32>>, a: &GridRect<i32>, b: &GridRect<i32>) {
        fn walk(out: &mut Vec<GridPoint<i32>>, r: &GridRect<i32>, other: &GridRect<i32>) {
            let mut x = r.x1;
            if x > r.x2 {
                return;
            }
            loop {
                let mut y = r.y1;
                if y <= r.y2 {
                    loop {
                        if other.x1 > x || other.y1 > y || other.x2 < x || other.y2 < y {
                            out.push(GridPoint { x, y });
                        }
                        let more = y < r.y2;
                        y = y.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
                let more = x < r.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        walk(out, a, b);
        walk(out, b, a);
    }

    /// Reads property `0x8a5f88e3`. If it holds at least two values (signed count comparison), the first two are returned as the outputs.
    pub fn requires_funding_to_animate(holder: &dyn PropertyHolderInterface, a: &mut u32, b: &mut u32) -> bool {
        let Some(p) = holder.get_property(PROP_FUNDING_TO_ANIMATE) else { return false };
        let v = p.get_property_value();
        if (v.get_count().cast_signed()) >= 2 {
            let data = v.uint32_values();
            // A short array reads as 0 (the count was compared above).
            *a = data.first().copied().unwrap_or_default();
            *b = data.get(1).copied().unwrap_or_default();
            return true;
        }
        false
    }

    /// Gets an occupant's actual funding for a purpose. Follows the occupant's lot, then the lot's building, then the building's property holder. The budget item for `purpose` supplies the local funding. Returns 0 on any miss.
    pub fn get_actual_funding_for_occupant(&self, occ: &Rc<dyn OccupantInterface>, purpose: u32) -> f32 {
        let lm = self.lot_manager.borrow().clone().expect("cSC4AnimationCoordinator +0x40 null (the original crashes)");
        let Some(lot) = lm.get_occupant_lot(Some(occ)) else { return 0.0 };
        let Some(building) = lot.get_building() else { return 0.0 };
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        let holder = building.as_occupant().as_property_holder();
        let bs = self.budget_sim.borrow().clone().expect("cSC4AnimationCoordinator +0x38 null (the original crashes)");
        if !bs.get_budget_item_for_purpose(holder.as_ref(), purpose, &mut item) {
            return 0.0;
        }
        item.local_funding
    }
    /// The visible rect (`visible_rect`) holds cell `(x, z)`, animations are on
    /// (`animations_enabled`), and the zoom (`zoom`) is at least `min_animation_zoom`.
    /// `update_animatable_occupants` and `set_occupant_animation` test these in this order.
    fn animates_cell(&self, x: i32, z: i32) -> bool {
        // Copy the state snapshot; borrow released before any external call.
        let st = *self.st.borrow();
        st.zoom >= st.min_animation_zoom
            && st.visible_rect.x1 <= x
            && st.visible_rect.y1 <= z
            && st.visible_rect.x2 >= x
            && st.visible_rect.y2 >= z
    }

    /// Decides whether an occupant should animate. If its property holder has property 0xea5393ed, the power simulator is asked whether the occupant is powered (not null-checked). The funding requirement gives a purpose and a percent. The occupant animates while the percent, as a float, is at most funding × 100.
    pub fn should_animate(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        if holder.has_property(PROP_REQUIRES_POWER_TO_ANIMATE) {
            let ps =
                self.power_sim.borrow().clone().expect("cSC4AnimationCoordinator +0x30 null (the original crashes)");
            if !ps.is_occupant_powered(Some(occ)) {
                return false;
            }
        }
        let (mut purpose, mut percent) = (0u32, 0u32);
        if Self::requires_funding_to_animate(holder.as_ref(), &mut purpose, &mut percent) {
            let funding = self.get_actual_funding_for_occupant(occ, purpose);
            let funding_pct = funding * 100.0f32;
            if percent.to_f32_lossy() > funding_pct {
                return false;
            }
        }
        true
    }

    /// Walks the set in creation order. Any occupant whose wanted state differs from its ticking flag (flag 32) is added to or removed from the tick manager. The wanted state is true only when the occupant should animate and lies inside the visible rect.
    pub fn update_animatable_occupants_in_set(&self, set: &OccupantSet, x: i32, z: i32) {
        self.update_occupants(set.iter().map(|o| o.0.clone()).collect(), x, z);
    }

    fn update_occupants(&self, occs: Vec<Rc<dyn OccupantInterface>>, x: i32, z: i32) {
        for occ in occs {
            // Extract `animations_enabled` before any external call; `should_animate` and
            // `add_to_tick_manager` may re-enter `do_message`, which writes `self.st`.
            let animations_enabled = self.st.borrow().animations_enabled;
            let want =
                if animations_enabled != 0 && self.animates_cell(x, z) { self.should_animate(&occ) } else { false };
            let ticking = occ.is_flag_set(K_OCCUPANT_FLAG_TICKING);
            if ticking ^ want {
                self.add_to_tick_manager(&occ, want);
            }
        }
    }

    /// The occupants of the set at `[x][z]` in creation order, None when it is empty (the
    /// `size != 0` test of the callers); copied out so the tick manager can call back.
    fn nonempty_set(&self, x: i32, z: i32) -> Option<Vec<Rc<dyn OccupantInterface>>> {
        let sets = self.occupant_sets.borrow();
        let set = &sets[x.wrap::<usize>()][z.wrap::<usize>()];
        if set.is_empty() {
            return None;
        }
        Some(set.iter().map(|o| o.0.clone()).collect())
    }

    /// Does nothing when there are no occupants (`occupant_count`). Otherwise visits each non-empty
    /// set in the rect, x outer and z inner, with both bounds inclusive, re-reading the bounds at
    /// every step.
    pub fn update_animatable_occupants(&self, r: &GridRect<i32>) {
        if self.st.borrow().occupant_count == 0 {
            return;
        }
        let mut x = r.x1;
        if x > r.x2 {
            return;
        }
        loop {
            let mut z = r.y1;
            if z <= r.y2 {
                let mut k = z.wrapping_sub(1);
                loop {
                    if let Some(occs) = self.nonempty_set(x, z) {
                        self.update_occupants(occs, x, z);
                    }
                    k = k.wrapping_add(1);
                    z = z.wrapping_add(1);
                    if k >= r.y2 {
                        break;
                    }
                }
            }
            let more = x < r.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
    }

    /// Updates the whole grid, using the rect (0, 0, grid - 1, grid - 1), when there are occupants
    /// (`occupant_count` is not zero).
    pub fn update_all_animatable_occupants(&self) {
        let (occupant_count, grid_size) = {
            let st = self.st.borrow();
            (st.occupant_count, st.grid_size)
        };
        if occupant_count == 0 {
            return;
        }
        let n = grid_size.wrapping_sub(1);
        self.update_animatable_occupants(&GridRect { x1: 0, y1: 0, x2: n, y2: n });
    }

    /// When there are occupants (`occupant_count`), sets `animations_enabled` to whether the
    /// preferences byte is greater than 1, or 0 without preferences. A change while initialized
    /// updates every set.
    pub fn evaluate_preferences(&self) {
        let (occupant_count, current_enabled) = {
            let st = self.st.borrow();
            (st.occupant_count, st.animations_enabled)
        };
        if occupant_count == 0 {
            return;
        }
        let enabled = match preferences_f16() {
            None => 0u8,
            Some(b) => u8::from(b > 1),
        };
        if current_enabled == enabled {
            return;
        }
        // Write then drop before update_all_animatable_occupants may re-enter.
        let is_initialized = {
            let mut st = self.st.borrow_mut();
            st.animations_enabled = enabled;
            st.initialized
        };
        if !is_initialized {
            return;
        }
        self.update_all_animatable_occupants();
    }

    /// Initializes the coordinator. Obtains the two filters (`animatable_filter`, `visible_filter`),
    /// the animation tick manager, occupant manager, power simulator, budget simulator and lot
    /// manager (`tick_manager` through `lot_manager`). Registers the five notifications when the
    /// message server exists. Reads the zoom (`zoom`) from the view utilities. Sets the grid to
    /// `CellCountX / 16` by `CellCountX / 16` sets (the Z cell count is also requested and its value
    /// ignored). Sets the visible rect, evaluates preferences, then sets `initialized` to true.
    pub fn init(&self) -> bool {
        if self.st.borrow().initialized {
            return true;
        }
        *self.animatable_filter.borrow_mut() = Some(Rc::new(AnimatableOccupantFilter));
        *self.visible_filter.borrow_mut() = Some(Rc::new(VisibleAnimatableOccupantFilter));
        *self.tick_manager.borrow_mut() = sl_atm();
        *self.occupant_manager.borrow_mut() = ctx().try_occupant_manager();
        *self.power_sim.borrow_mut() = ctx().try_power_sim();
        *self.budget_sim.borrow_mut() = ctx().try_budget_sim();
        *self.lot_manager.borrow_mut() = ctx().try_lot_manager();
        if let Some(ms2) = ms2() {
            let me = self.as_target();
            for m in COORDINATOR_MESSAGES {
                ms2.add_notification(&me, m);
            }
        }
        let vu = view_utilities();
        self.st.borrow_mut().zoom = view_zoom(&vu);
        let city = ctx().city();
        let cx = city.cell_count_x();
        let _ = city.cell_count_z();
        let n = cx / 16;
        self.st.borrow_mut().grid_size = n;
        {
            let mut sets = self.occupant_sets.borrow_mut();
            sets.resize_with(n.max(0).wrap::<usize>(), Vec::new);
            for row in sets.iter_mut() {
                row.resize_with(n.max(0).wrap::<usize>(), OccupantSet::new);
            }
        }
        let mut r = self.st.borrow().visible_rect;
        self.rect_to_occupant_set_rect(&vu.view_rect(), &mut r);
        self.st.borrow_mut().visible_rect = r;
        self.evaluate_preferences();
        self.st.borrow_mut().initialized = true;
        true
    }

    /// When there are occupants (`occupant_count`), converts the city cell rect to occupant-set
    /// cells, then updates the occupants in it.
    pub fn update_animatable_occupants_city_cell_rect(&self, r: &GridRect<i32>) {
        if self.st.borrow().occupant_count == 0 {
            return;
        }
        let mut l = GridRect::default();
        self.city_cell_rect_to_occupant_set_rect(r, &mut l);
        self.update_animatable_occupants(&l);
    }

    /// Updates the bounding rect of the occupant's lot. The lot is read from the occupant without a null check.
    pub fn do_occupant_budget_changed(&self, occ: &Rc<dyn OccupantInterface>) {
        let lm = self.lot_manager.borrow().clone().expect("cSC4AnimationCoordinator +0x40 null (the original crashes)");
        let Some(lot) = lm.get_occupant_lot(Some(occ)) else { return };
        let mut r = GridRect::default();
        lot.get_bounding_rect(&mut r);
        self.update_animatable_occupants_city_cell_rect(&r);
    }

    /// Updates the visible rect in occupant-set cells. Does nothing if the rect is unchanged. When
    /// there are occupants and zoom (`zoom`) is at least `min_animation_zoom`, the cells entering or
    /// leaving the rect are updated after the new rect is stored. Otherwise the rect is only stored.
    pub fn update_visible_occupant_set_rect(&self) {
        let Some(vu) = ctx().try_view_utilities() else { return };
        let mut new = GridRect::default();
        self.rect_to_occupant_set_rect(&view_rect(&vu), &mut new);
        let (old, occupant_count, zoom, min_zoom) = {
            let st = self.st.borrow();
            (st.visible_rect, st.occupant_count, st.zoom, st.min_animation_zoom)
        };
        if new == old {
            return;
        }
        if occupant_count != 0 && zoom >= min_zoom {
            let mut diffs = Vec::new();
            Self::get_cell_rect_differences(&mut diffs, &new, &old);
            // Commit before update_occupants may re-enter do_message.
            self.st.borrow_mut().visible_rect = new;
            for p in diffs {
                if let Some(occs) = self.nonempty_set(p.x, p.y) {
                    self.update_occupants(occs, p.x, p.y);
                }
            }
        } else {
            self.st.borrow_mut().visible_rect = new;
        }
    }

    /// Returns false if the animatable filter (`animatable_filter`) rejects the occupant. Otherwise
    /// the occupant is inserted into or erased from its set, `occupant_count` follows the size change,
    /// and the occupant enters or leaves the tick manager when its wanted state differs from its
    /// ticking flag. The return value is always false.
    pub fn set_occupant_animation(&self, occ: &Rc<dyn OccupantInterface>, add: bool) -> bool {
        let filter = self
            .animatable_filter
            .borrow()
            .clone()
            .expect("cSC4AnimationCoordinator +0x20 null (the original crashes)");
        if !filter.is_occupant_included(occ) {
            return false;
        }
        let (mut x, mut z) = (0, 0);
        self.get_occupant_set_cell(&**occ, &mut x, &mut z);
        let (old, new) = {
            let mut sets = self.occupant_sets.borrow_mut();
            let set = &mut sets[x.wrap::<usize>()][z.wrap::<usize>()];
            let old = set.len();
            if add {
                set.insert(occupant_key(occ));
            } else {
                set.remove(&occupant_key(occ));
            }
            (old, set.len())
        };
        // Update occupant_count; drop borrow before the external calls below.
        let animations_enabled = {
            let mut st = self.st.borrow_mut();
            st.occupant_count =
                st.occupant_count.wrapping_add((new.trunc::<u32>()).wrapping_sub(old.trunc::<u32>()).cast_signed());
            st.animations_enabled
        };
        let want =
            if animations_enabled != 0 && add && self.animates_cell(x, z) { self.should_animate(occ) } else { false };
        if occ.is_flag_set(K_OCCUPANT_FLAG_TICKING) ^ want {
            self.add_to_tick_manager(occ, want);
        }
        false
    }
}

impl MessageTarget2Interface for AnimationCoordinator {
    /// Handles a message. For the zoom/rotation message (id -1497917950), the old and new {zoom, rotation} pairs are read through raw pointers supplied by the camera.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match msg.get_type().cast_signed() {
            1784665085 => {
                assert!(msg.get_unknown().is_some(), "the budget-changed message carries its occupant");
                if let Some(occ) = framework::message2::take_unknown::<dyn OccupantInterface>(&**msg) {
                    self.do_occupant_budget_changed(&occ);
                }
                true
            }
            -1497917950 => {
                // `GetVoid1` and `GetVoid2` point to the old and new {zoom, rotation} pairs of the
                // camera control, which is repr(C). The camera control sends this synchronously, so
                // both pairs are alive and readable for the duration.
                let read = |n: usize| {
                    let p = msg.get_data(n).wrap::<usize>() as *const u32;
                    assert!(!p.is_null(), "GetVoid{n} null (the original dereferences it)");
                    // SAFETY: p points to the camera's pair of adjacent u32s, alive during send.
                    unsafe { [*p, *p.add(1)] }
                };
                let [a, b] = [read(1), read(2)];
                // Write the new zoom; drop the borrow before the update calls below.
                let (occupant_count, min_zoom) = {
                    let mut st = self.st.borrow_mut();
                    st.zoom = b[0].cast_signed();
                    (st.occupant_count, st.min_animation_zoom)
                };
                if occupant_count == 0 {
                    return true;
                }
                let zoom_changed = a[1] != b[1];
                let old_above = a[0].cast_signed() >= min_zoom;
                let new_above = b[0].cast_signed() >= min_zoom;
                if !(new_above && zoom_changed && old_above) && old_above == new_above {
                    return true;
                }
                let mut r = self.st.borrow().visible_rect;
                self.rect_to_occupant_set_rect(&view_rect(&view_utilities()), &mut r);
                self.st.borrow_mut().visible_rect = r;
                self.update_all_animatable_occupants();
                true
            }
            -1497917934 => {
                self.update_visible_occupant_set_rect();
                true
            }
            589021073 => {
                self.evaluate_preferences();
                true
            }
            -1979208192 => {
                let r = GridRect {
                    x1: msg.get_data(1).trunc::<i32>(),
                    y1: msg.get_data(2).trunc::<i32>(),
                    x2: msg.get_data(3).trunc::<i32>(),
                    y2: msg.get_data(4).trunc::<i32>(),
                };
                self.update_animatable_occupants_city_cell_rect(&r);
                true
            }
            _ => true,
        }
    }
}

impl Object for AnimationCoordinator {
    // Returns this for the `Object` interface (id 1) and for the message target interface. The typed query does not AddRef, since the `Rc` is the reference.
    framework::interfaces! { AnimationCoordinator {
        dyn Object,
        dyn MessageTarget2Interface,
    } }
    // `AddRef` and `Release` do nothing beyond the count. There is no last-release action, because the `Rc` counts references.
}

#[cfg(test)]
mod tests {
    use super::*;
    use av_testkit::api::FakeOccupantInterface;

    /// An occupant that is only an identity with a creation serial.
    struct Serial(u64);
    impl Object for Serial {}
    impl FakeOccupantInterface for Serial {
        fn creation_serial(&self) -> u64 {
            self.0
        }
    }

    /// The set walks occupants by creation serial however their addresses run, and removing then
    /// re-inserting an occupant puts it back at its serial's place.
    #[test]
    fn occupant_set_walks_in_creation_order_not_address_order() {
        let objs: Vec<Rc<dyn OccupantInterface>> =
            (0..16u64).map(|i| Rc::new(Serial(i)) as Rc<dyn OccupantInterface>).collect();
        // Insert in an order that matches neither the serials nor the addresses.
        let mut set = OccupantSet::new();
        let mut by_addr: Vec<usize> = (0..objs.len()).collect();
        by_addr.sort_by_key(|&i| std::cmp::Reverse(Rc::as_ptr(&objs[i]).cast::<()>() as usize));
        for &i in &by_addr {
            set.insert(occupant_key(&objs[i]));
        }
        let walk = |s: &OccupantSet| s.iter().map(|o| o.0.creation_serial()).collect::<Vec<_>>();
        assert_eq!(walk(&set), (0..16).collect::<Vec<_>>());
        assert!(!set.insert(occupant_key(&objs[3])), "a second insert is a no-op");
        assert!(set.remove(&occupant_key(&objs[3])));
        assert_eq!(set.len(), 15);
        set.insert(occupant_key(&objs[3]));
        assert_eq!(walk(&set), (0..16).collect::<Vec<_>>());
    }
}
