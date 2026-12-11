//! Shared fakes besides [`FakeCity`](crate::FakeCity): stored inputs and recorded calls, no
//! behaviour of the original.

use std::cell::Cell;
use std::rc::Rc;

use av_api::FakeSimulatorInterface;
use framework::Object;

/// A SimulatorInterface whose date is the stored one. It records the out pointers of the last
/// GetSimDate(int*, int*, int*, int*, int*) (slot 7) and counts EmergencyPause/EmergencyResume.
#[derive(Default)]
pub struct FakeSimulator {
    pub year: Cell<i32>,
    pub month: Cell<i32>,
    pub day: Cell<i32>,
    /// Which of the five out pointers the last `GetSimDate` call passed (year, month, day of month,
    /// day of year, week day); None before the first call.
    pub last_date_outs: Cell<Option<[bool; 5]>>,
    pub emergency_pauses: Cell<u32>,
    pub emergency_resumes: Cell<u32>,
    /// `IsPaused` / `IsEmergencyPaused` answers.
    pub paused: Cell<bool>,
    pub emergency_paused: Cell<bool>,
    /// `RemoveAgentByTarget` calls.
    pub agents_removed: Cell<u32>,
}

impl FakeSimulator {
    pub fn new() -> FakeSimulator {
        FakeSimulator::default()
    }

    pub fn with_year(self, year: i32) -> FakeSimulator {
        self.year.set(year);
        self
    }

    pub fn rc(self) -> Rc<FakeSimulator> {
        Rc::new(self)
    }
}

impl Object for FakeSimulator {}

impl FakeSimulatorInterface for FakeSimulator {
    fn get_sim_date_fields(
        &self,
        year: Option<&mut i32>,
        month: Option<&mut i32>,
        day: Option<&mut i32>,
        day_of_year: Option<&mut i32>,
        week_day: Option<&mut i32>,
    ) {
        self.last_date_outs.set(Some([
            year.is_some(),
            month.is_some(),
            day.is_some(),
            day_of_year.is_some(),
            week_day.is_some(),
        ]));
        if let Some(y) = year {
            *y = self.year.get();
        }
        if let Some(m) = month {
            *m = self.month.get();
        }
        if let Some(d) = day {
            *d = self.day.get();
        }
        if let Some(d) = day_of_year {
            *d = 0;
        }
        if let Some(d) = week_day {
            *d = 0;
        }
    }
    fn emergency_pause(&self) {
        self.emergency_pauses.set(self.emergency_pauses.get() + 1);
    }
    fn emergency_resume(&self) {
        self.emergency_resumes.set(self.emergency_resumes.get() + 1);
    }
    fn is_paused(&self) -> bool {
        self.paused.get()
    }
    fn is_emergency_paused(&self) -> bool {
        self.emergency_paused.get()
    }
    fn remove_agent_by_target(&self, _t: Option<&framework::message2::TargetRef>) -> bool {
        self.agents_removed.set(self.agents_removed.get() + 1);
        true
    }
}

/// A DisasterInstance that answers its stored ID (`GetID`, slot 5), phase (`GetPhase`) and
/// location (`GetLocation`: false while None). interface answers DisasterInstance and
/// Object, so it also travels in a message's typed `Object` slot.
#[derive(Default)]
pub struct FakeDisasterInstance {
    pub id: Cell<i32>,
    pub phase: Cell<i32>,
    pub location: Cell<Option<(i32, i32)>>,
}

impl FakeDisasterInstance {
    pub fn with_id(id: i32) -> Rc<FakeDisasterInstance> {
        Rc::new(FakeDisasterInstance { id: Cell::new(id), ..Default::default() })
    }

    /// An instance of `id` in `phase`, where `1` is the active phase.
    pub fn with_phase(id: i32, phase: i32) -> Rc<FakeDisasterInstance> {
        let i = FakeDisasterInstance::with_id(id);
        i.phase.set(phase);
        i
    }
}

impl Object for FakeDisasterInstance {
    framework::interfaces! { FakeDisasterInstance { dyn av_api::DisasterInstance, dyn Object } }
}

impl av_api::FakeDisasterInstance for FakeDisasterInstance {
    fn get_id(&self) -> i32 {
        self.id.get()
    }
    fn get_phase(&self) -> i32 {
        self.phase.get()
    }
    fn get_location(&self, x: &mut i32, z: &mut i32) -> bool {
        match self.location.get() {
            Some((a, b)) => {
                *x = a;
                *z = b;
                true
            }
            None => false,
        }
    }
    fn shutdown(&self) -> bool {
        true
    }
}

/// The app window as `SL::spWinApp` (`cWinApp`): `View3D` answers the stored view; the other
/// functions are not reached by the tests that use it.
pub struct FakeWinApp {
    pub view: Option<Rc<dyn av_api::View3DWinInterface>>,
}

impl FakeWinApp {
    pub fn new(view: Option<Rc<dyn av_api::View3DWinInterface>>) -> FakeWinApp {
        FakeWinApp { view }
    }
}

impl av_api::WinAppInterface for FakeWinApp {
    fn get_frame_rate(&self) -> f32 {
        unreachable!("fake WinSC4AppInj::get_frame_rate")
    }
    fn get_frame_count(&self) -> i32 {
        unreachable!("fake WinSC4AppInj::get_frame_count")
    }
    fn view_3d(&self) -> Option<Rc<dyn av_api::View3DWinInterface>> {
        self.view.clone()
    }
    fn create_region_screen(&self) -> bool {
        unreachable!("fake WinSC4AppInj::create_region_screen")
    }
    fn destroy_current_screen(&self) -> bool {
        unreachable!("fake WinSC4AppInj::destroy_current_screen")
    }
}

/// The animation tick manager (`SL::ATM()`, service 0x86ad10ec): `AddTickableObject` and
/// `RemoveTickableObject` keep the targets with their priority; [`FakeAnimationTickManager::tick`]
/// hands each one the 0x86ad10ee message the real manager's `DoAnimationTick` sends (data2 = the
/// elapsed ms), in priority order.
#[derive(Default)]
pub struct FakeAnimationTickManager {
    pub targets: std::cell::RefCell<Vec<(framework::message2::TargetRef, u32)>>,
}

impl FakeAnimationTickManager {
    pub fn rc() -> Rc<FakeAnimationTickManager> {
        Rc::new(FakeAnimationTickManager::default())
    }

    /// The priorities of the registered targets, in registration order.
    pub fn priorities(&self) -> Vec<u32> {
        self.targets.borrow().iter().map(|(_, p)| *p).collect()
    }

    /// One animation tick of `ms` milliseconds to every registered target.
    pub fn tick(&self, ms: u64) {
        let mut all = self.targets.borrow().clone();
        all.sort_by_key(|(_, p)| *p);
        let m = crate::Msg::new().data(2, ms).message(0x86ad_10ee);
        for (t, _) in all {
            t.do_message(&m);
        }
    }
}

impl Object for FakeAnimationTickManager {}

impl av_api::FakeAnimationTickManagerInterface for FakeAnimationTickManager {
    fn add_tickable_object(&self, target: Option<&framework::message2::TargetRef>, priority: u32) -> bool {
        let Some(t) = target else { return false };
        self.targets.borrow_mut().push((t.clone(), priority));
        true
    }
    fn remove_tickable_object(&self, target: Option<&framework::message2::TargetRef>, priority: u32) -> bool {
        let Some(t) = target else { return false };
        let mut v = self.targets.borrow_mut();
        let n = v.len();
        v.retain(|(x, p)| !(std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(t)) && *p == priority));
        v.len() != n
    }
}

/// A SimGridInterface<T> whose every cell (and every average) is `value`.
pub struct FakeGrid<T: Copy + 'static> {
    pub value: Cell<T>,
}

impl<T: Copy + 'static> FakeGrid<T> {
    pub fn uniform(value: T) -> Rc<FakeGrid<T>> {
        Rc::new(FakeGrid { value: Cell::new(value) })
    }
}

impl<T: Copy + 'static> Object for FakeGrid<T> {}

impl<T: Copy + 'static> av_api::FakeSimGridInterface<T> for FakeGrid<T> {
    fn get_cell_value(&self, _x: i32, _z: i32) -> T {
        self.value.get()
    }
    fn get_average_value_in_cell_rect(&self, _x: i32, _z: i32, _w: i32, _h: i32) -> T {
        self.value.get()
    }
}

mod grid_impl {
    use super::FakeGrid;
    use av_api::*;
    av_api::fake_impl_SimGridInterface!([T: Copy + 'static] FakeGrid<T>);
}

/// The effects manager (`SL::spEffectsManager)`: `CreateVisualEffect` by name records the name and
/// fails (no effect), as for a name the shipped effect directory lacks.
#[derive(Default)]
pub struct FakeEffectsManager {
    pub requested: std::cell::RefCell<Vec<String>>,
}

impl Object for FakeEffectsManager {}

impl av_api::FakeEffectsManagerInterface for FakeEffectsManager {
    fn create_visual_effect_by_name(
        &self,
        name: &str,
        out_effect: &mut Option<Rc<dyn av_api::VisualEffectInterface>>,
    ) -> bool {
        self.requested.borrow_mut().push(name.to_string());
        *out_effect = None;
        false
    }
}

/// `SL::spCommandServer` (CommandServerInterface): `RegisterCommand` and `UnregisterCommand` record the
/// command IDs and succeed; the other slots are not reached by the tests that use it.
#[derive(Default)]
pub struct FakeCommandServer {
    pub registered: std::cell::RefCell<Vec<(u32, String)>>,
    pub unregistered: std::cell::RefCell<Vec<u32>>,
}

impl av_api::sl::FakeCommandServerInterface for FakeCommandServer {
    fn register_command(&self, id: u32, name: &str, _description: Option<&str>) -> bool {
        self.registered.borrow_mut().push((id, name.to_string()));
        true
    }
    fn unregister_command(&self, id: u32) -> bool {
        self.unregistered.borrow_mut().push(id);
        true
    }
}

/// `MacDisplay` as the graphic system holds it (`GraphicSystemImpl::set_platform`): `GetNthNativeResolution`
/// answers the stored table; the other queries are not reached by the tests that use it.
pub struct FakeDisplay {
    pub native_resolutions: Vec<(u32, u32)>,
}

impl graphic::simgl::graphic_system::PlatformDisplay for FakeDisplay {
    fn current_mode(&self) -> (u32, u32, u32) {
        unreachable!("fake MacDisplay::GetCurrentMode")
    }
    fn window_max_sizes(&self) -> (i32, i32) {
        unreachable!("fake NCT_GetWindowMaxSizes")
    }
    fn nth_native_resolution(&self, n: usize) -> (u32, u32) {
        self.native_resolutions
            .get(n)
            .copied()
            .unwrap_or_else(|| panic!("fake GetNthNativeResolution: {n} out of range"))
    }
}

/// Installs a graphics system, reachable through `GS()`, backed by a [`FakeDisplay`] that reports `native_resolutions` as its native resolutions.
pub fn install_native_resolutions(native_resolutions: &[(u32, u32)]) {
    let gs = graphic::simgl::graphic_system::GraphicSystemImpl::new();
    gs.set_platform(Rc::new(FakeDisplay { native_resolutions: native_resolutions.to_vec() }));
    graphic::services::register(graphic::ids::SERVICE_GZGRAPHICSYSTEM, gs);
}

/// An object with no interface of its own: what a fake hands out where only "something was
/// found" matters (a resource the code under test only checks for).
pub struct Opaque;

impl framework::Object for Opaque {}
