//! Behaviour tests of the budget windows (BudgetUIWinProc, SubBudgetWindow): the
//! department window a budget row opens, built by its window procedure when its WinGen is
//! initialised. The game's UI resources come from the installed .dat files (`Dat::Game`), the
//! simulators are fakes by interface, the windows are av_win's (`av_win::testing`). The inventory is
//! tests/BEHAVIOURS.md.

use std::cell::Cell;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_testkit::api::*;
use av_testkit::original;
use av_ui::sub_budget_window::SubBudgetWindow;
use av_win::WinRef;

/// The content window and the empty-state frame take their window ids from the sub-budget window setup, via `on_init` and `SetEmptyWindow`.
const ID_DEPARTMENT_WINDOW: u32 = 0x0423_278f;
const ID_CONTENT: u32 = 0x0423_278e;
const ID_EMPTY_FRAME: u32 = 0x0423_278d;
/// The ordinance page: the sub-budget window is created with its third argument set to 1,
/// and the init check compares against 1.
const PAGE_ORDINANCES: u32 = 1;

/// A city with no ordinances counts zero and shows the empty-state window via `SetEmptyWindow`.
#[derive(Default)]
struct NoOrdinances {
    asked: Cell<u32>,
}
impl Object for NoOrdinances {}
impl FakeOrdinanceSimulatorInterface for NoOrdinances {
    fn get_ordinance_available_count(&self) -> i32 {
        self.asked.set(self.asked.get() + 1);
        0
    }
    fn get_ordinance_available_array(&self, _ids: &mut [u32], count: &mut u32) -> i32 {
        *count = 0;
        0
    }
}

/// A simulator that counts `HiddenPause` / `HiddenResume`.
#[derive(Default)]
struct PauseCounter {
    hidden: Cell<i32>,
}
impl Object for PauseCounter {}
impl FakeSimulatorInterface for PauseCounter {
    fn hidden_pause(&self) {
        self.hidden.set(self.hidden.get() + 1);
    }
    fn hidden_resume(&self) {
        self.hidden.set(self.hidden.get() - 1);
    }
}

/// RenderProperties without kPreferOpaque (`cSLBuffer::Load` reads bool 33).
struct RenderProperties;
impl Object for RenderProperties {}
impl FakeRenderPropertiesInterface for RenderProperties {
    fn bool_value(&self, _id: u32) -> bool {
        false
    }
}

/// The images of the budget windows. The port has no GimexFactory resource factory for the PNG
/// type yet (avenue's `AppSLBufferRm` decodes the records itself), so `cSLBuffer::Load` gets a blank
/// 300x200 buffer for every key: the layout reads only the image sizes.
struct BlankImages;
struct Blank(Rc<dyn graphic::BufferInterface>);
impl av_lib::sl_buffer::BufferResource for Blank {
    fn get_buffer(&self) -> Option<Rc<dyn graphic::BufferInterface>> {
        Some(self.0.clone())
    }
}
impl av_lib::sl_buffer::SLBufferResourceManager for BlankImages {
    fn test_for_key(&self, _key: &mut PersistResourceKey) -> bool {
        false
    }
    fn get_resource(
        &self,
        _key: &PersistResourceKey,
        _iid: u32,
        out: &mut Option<Rc<dyn av_lib::sl_buffer::BufferResource>>,
        _color_type: u32,
    ) -> bool {
        let b = graphic::PixelBuffer::new();
        assert!(graphic::BufferInterface::init(&*b, 300, 200, graphic::color_type::BufferColorType::new(1, 32)));
        *out = Some(Rc::new(Blank(b)));
        true
    }
    fn get_private_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: &mut Option<Rc<dyn av_lib::sl_buffer::BufferResource>>,
        color_type: u32,
    ) -> bool {
        self.get_resource(key, iid, out, color_type)
    }
}

fn world(ord: Rc<NoOrdinances>, sim: Rc<PauseCounter>) -> Option<World> {
    if !Dat::Game.installed() {
        eprintln!("skipped: the game's .dat files are not installed");
        return None;
    }
    let w = World::builder()
        .classes(av_ui::CLASSES)
        .bus()
        .resources(Dat::Game)
        .ordinance_sim(ord as Rc<dyn OrdinanceSimulatorInterface>)
        .simulator(sim as Rc<dyn SimulatorInterface>)
        .render_properties(Rc::new(RenderProperties))
        .build();
    ctx().set_sp_rm_buffer(Some(Rc::new(BlankImages)));
    Some(w)
}

/// The department window is a window with id 0x0423278f whose message procedure is the sub-budget window handler. When it is initialised (added to the main window, which inits it), it receives the Init message 0xa2bf8ad0, and `on_init` answers: `HiddenPause` on the simulator, the content window 0x0423278e added as a child, and, for the ordinance page of a city without ordinances, `SetEmptyWindow`'s frame 0x0423278d.
/// Every budget row's window (B0326) is built only by that message; with another id the window came up empty and the player could not fund a department (B0058, B0059).
#[test]
fn the_department_window_builds_itself_on_its_init_message() {
    let init = original!("cSC4SubBudgetWindow::DoWinMsg", "cmpl $0xa2bf8ad0: Init -> on_init");
    let empty = original!("cSC4SubBudgetWindow::initOrdinanceBudget", "no ordinance -> SetEmptyWindow");
    let ord = Rc::new(NoOrdinances::default());
    let sim = Rc::new(PauseCounter::default());
    let Some(_w) = world(ord.clone(), sim.clone()) else { return };
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().expect("the main window");

    let sub = SubBudgetWindow::new();
    let mut out: Option<WinRef> = None;
    let proc_: Rc<dyn av_win::win::WinProcInterface> = sub.clone();
    assert!(sub.create_sub_budget_window(&mut out, PAGE_ORDINANCES, 0, 0, Some(proc_)));
    let win = out.expect("CreateSubBudgetWindow's window");
    assert_eq!(win.get_id(), ID_DEPARTMENT_WINDOW);
    assert_eq!(sim.hidden.get(), 0, "not paused before the window is initialised");

    assert!(main.child_add(&win), "ChildAdd of an initialised parent inits the window");
    assert_eq!(sim.hidden.get(), 1, "{init}: on_init's HiddenPause");
    assert!(win.get_child_window_from_id_recursive(ID_CONTENT).is_some(), "{init}: the content cGZWinGen");
    assert!(ord.asked.get() > 0, "{init}: initOrdinanceBudget counted the ordinances");
    assert!(win.get_child_window_from_id_recursive(ID_EMPTY_FRAME).is_some(), "{empty}");
    sub.destroy_sub_budget_window();
}
