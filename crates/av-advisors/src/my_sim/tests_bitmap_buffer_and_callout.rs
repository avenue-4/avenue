//! Unit tests for the bitmap buffer retrieval, the residence callout display, the shutdown removal of the stored entry, model resource key lookup, the 3D view input control calls of the sim tools, and the move-in, dispatch and pylon constructors and lookup.
use super::*;
use av_iface::prelude::ctx;
use std::fmt::Write as _;

struct T0;
impl TimerStream for T0 {
    fn reset(&mut self) {}
    fn set_units(&mut self, _: u32) {}
    fn set_elapsed_time(&mut self, _: u64) {}
    fn stop(&mut self) {}
    fn start(&mut self) {}
    fn get_units(&self) -> u32 {
        5
    }
    fn get_elapsed_time(&self) -> u64 {
        0
    }
    fn is_timer_running(&self) -> bool {
        false
    }
}

fn sim() -> Rc<MySim> {
    MySim::blank([Box::new(T0), Box::new(T0), Box::new(T0)])
}

fn buffer() -> Rc<dyn BufferInterface> {
    graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>
}

/// A buffer resource that hands out its buffer, as the buffer wrapper expects to receive it.
struct Res(Option<Rc<dyn BufferInterface>>);
impl ::av_lib::sl_buffer::BufferResource for Res {
    fn get_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.0.clone()
    }
}

/// `SL::spRM`'s `GetResource` as the buffer callers use it: logs the key, the iid and a3, and
/// answers `ok` with the resource.
struct Rm {
    ok: bool,
    buf: Option<Rc<dyn BufferInterface>>,
    log: RefCell<String>,
}
impl ::av_lib::sl_buffer::SLBufferResourceManager for Rm {
    fn test_for_key(&self, _: &mut PersistResourceKey) -> bool {
        false
    }
    fn get_resource(
        &self,
        k: &PersistResourceKey,
        iid: u32,
        out: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        color_type: u32,
    ) -> bool {
        writeln!(
            self.log.borrow_mut(),
            "GetResource {:08x} {:08x} {:08x} {iid:08x} {color_type}",
            k.type_id,
            k.group_id,
            k.instance_id
        )
        .unwrap();
        if self.ok {
            *out = Some(Rc::new(Res(self.buf.clone())));
        }
        self.ok
    }
    fn get_private_resource(
        &self,
        _: &PersistResourceKey,
        _: u32,
        _: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        _: u32,
    ) -> bool {
        unreachable!("GetPrivateResource")
    }
}

#[test]
fn get_bitmap_buffer_by_id_goes_through_sp_rm() {
    let s = sim();
    s.bitmap_id.set(0x1234);
    for (ok, has_buf, want) in [(false, true, false), (true, false, false), (true, true, true)] {
        let b = buffer();
        let rm = Rc::new(Rm { ok, buf: has_buf.then(|| b.clone()), log: RefCell::new(String::new()) });
        ctx().set_sp_rm_buffer(Some(rm.clone()));
        let out = s.get_bitmap_buffer();
        assert_eq!(out.is_some(), want);
        if want {
            assert!(std::ptr::addr_eq(Rc::as_ptr(out.as_ref().unwrap()), Rc::as_ptr(&b)));
        }
        assert_eq!(rm.log.borrow().as_str(), "GetResource 856ddbac 46a006b0 00001234 06f1568e 0\n");
    }
    ctx().set_sp_rm_buffer(None);
}

thread_local! {
    /// What the GimexFactory class getter of the test does: None panics (COM must not be
    /// asked), Some(None) logs and fails, Some(Some(f)) logs and hands out `f`.
    #[allow(clippy::option_option, reason = "None / Some(None) / Some(Some(f)) are three distinct test behaviours")]
    static GIMEX_CLASS: RefCell<Option<Option<Rc<dyn ::av_iface::gz::GimexFactoryInterface>>>> = const { RefCell::new(None) };
    static GIMEX_ASKED: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };
}

#[test]
fn model_resource_key_is_the_automaton_key_or_zero() {
    let v = ::av_automata::automata_leaves::SC4VehicleCom::new();
    let a: Rc<dyn AutomatonInterface> = v;
    let k = |t, g, i| PersistResourceKey { type_id: t, group_id: g, instance_id: i };
    *::av_automata::automata::automaton_class(&a).automaton().model_keys.borrow_mut() = vec![k(1, 2, 3), k(4, 5, 6)];
    assert_eq!(automaton_model_resource_key(&a, 0), k(1, 2, 3));
    assert_eq!(automaton_model_resource_key(&a, 1), k(4, 5, 6));
    assert_eq!(automaton_model_resource_key(&a, 2), k(0, 0, 0));
    assert_eq!(automaton_model_resource_key(&a, -1), k(0, 0, 0));
}

#[test]
fn my_sim_tools_answer_the_view_input_control_slots() {
    let h = crate::my_sim_input_contro_change_house::MySimInputControlChangeHouse::new().into_rc();
    let c: &dyn ViewInputControlInterface = &*h;
    assert!(!c.should_stack());
    assert!(!c.on_key_down(1, 0));
    c.set_id(0x77);
    assert_eq!(c.get_id(), 0x77);
    assert!(framework::object::RoleLookup::role::<dyn ViewInputControlInterface>(&h).is_some());
    let m = crate::my_sim_input_control_move_in::MySimInputControlMoveIn::new();
    let c: &dyn ViewInputControlInterface = &m;
    assert!(!c.should_stack());
    c.set_id(5);
    assert_eq!(c.get_id(), 5);
    let j = crate::my_sim_input_contro_change_job::MySimInputControlChangeJob::new();
    let c: &dyn ViewInputControlInterface = &j;
    assert!(!c.should_stack());
    // Not initialized: Shutdown is a no-op that answers true.
    assert!(c.shutdown());
}

/// Behaviour: the residence balloon asks for font style -1470162301 for its text.
/// Why: the original's ShowResidence passes that style to the callout box; an id that names no style leaves the balloon without the game's font.
#[test]
fn b0060_residence_balloon_uses_the_originals_text_font_style() {
    assert_eq!(RESIDENCE_CALLOUT_TEXT_FONT, (-1_470_162_301i32).cast_unsigned());
}

/// An LTEXT source with no texts that records the instances it is asked for.
struct AskedTexts(Rc<RefCell<Vec<u32>>>);
impl ::av_lib::sl_string::SLStringEnv for AskedTexts {
    fn current_language(&self) -> u32 {
        0
    }
    fn get_ltext(
        &self,
        _: &Rc<dyn av_iface::PersistResourceManagerInterface>,
        key: &PersistResourceKey,
    ) -> Option<String> {
        if key.group_id == MY_SIM_STRING_GROUP {
            self.0.borrow_mut().push(key.instance_id);
        }
        None
    }
}

/// Behaviour: the Find dialog for a job outside the city loads its title from string 712538087 and its body from string 175667186 of the My Sim group (B0061, B0062).
/// Why: the original builds the dialog from those two localised strings; an id with no string shows an empty dialog.
#[test]
fn b0061_b0062_find_out_of_town_job_dialog_loads_the_originals_strings() {
    let asked = Rc::new(RefCell::new(Vec::new()));
    ctx().set_rm(Some(Rc::new(av_iface::sl::FnResourceManager::default())));
    ctx().set_sl_string_env(Some(Rc::new(AskedTexts(asked.clone()))));
    let s = sim();
    *s.job_city_name.borrow_mut() = Some(EngineString::from_str("Elsewhere"));
    s.find_out_of_town_job_dialog();
    ctx().set_sl_string_env(None);
    ctx().set_rm(None);
    assert_eq!(*asked.borrow(), vec![712_538_087, 175_667_186]);
}

/// Behaviour: setting a car or pedestrian model takes the button bitmap from property -335782306 of the model's exemplar (B0063).
/// Why: SetCar and SetPedestrian of the original read that property; under any other id the sim keeps button 0 and the UI shows no vehicle picture.
#[test]
fn b0063_car_and_pedestrian_models_read_the_originals_button_bitmap_property() {
    let ex = ::av_lib::sc_res_exemplar::ResExemplar::new();
    let holder = ResExemplarInterface::as_isc_property_holder(&*ex).expect("the exemplar's holder");
    ::av_lib::property::PropertyHelp::set_property_value_sint32(&*holder, (-335_782_306i32).cast_unsigned(), 0x1234);
    let ex: Rc<dyn ResExemplarInterface> = ex;
    let s = sim();
    let default = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    s.model_from_exemplar(Some(&ex), &default, &s.key_3c0, &|v| s.put_car_button_bitmap(v));
    assert_eq!(s.car_button_bitmap(), 0x1234);
}

#[test]
fn dispatch_control_and_pylon_constructors() {
    let s = sim();
    let ctl = new_input_control_dispatch(&s);
    let d =
        (ctl.as_ref() as &dyn Any).downcast_ref::<crate::my_sim_input_control_dispatch::MySimInputControlDispatch>();
    let d = d.expect("cSC4MySimInputControlDispatch");
    assert!(d.my_sim.borrow().as_ref().is_some_and(|m| Rc::ptr_eq(m, &s)));
    assert_eq!(d.value_48.get(), 4);
    assert_eq!(d.timer.borrow().get_units(), 4);
    let p = new_pylon_occupant();
    assert_eq!(p.get_ui_state().0, 1);
}
