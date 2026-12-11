use super::*;

/// No framework: the fallback of `CreateProp` builds each class.
#[test]
fn create_prop_fallback_builds_the_visual_effect() {
    let p = new_prop_occupant(PROP_CLASS_VISUAL_EFFECT);
    // The CLSID query interface answers, and the object reports its class ID through `GetCLSID`.
    assert!(Object::by_id(p.clone(), PROP_CLASS_VISUAL_EFFECT).is_some());
    let ser = framework::object::RoleLookup::role::<dyn Serializable>(&p).expect("cIGZSerializable face");
    assert_eq!(ser.get_gzclsid(), PROP_CLASS_VISUAL_EFFECT);
    let fx = framework::object::RoleLookup::role::<dyn PropOccupantVisualEffectInterface>(&p)
        .expect("cISC4PropOccupantVisualEffect face");
    // No effect yet: StopEffect is false, StartEffect false and the extra flag is set.
    assert!(!fx.stop_effect(true));
    assert!(!fx.start_effect(true));
    // The other classes keep their fallbacks.
    let d = new_prop_occupant(PROP_CLASS_TERRAIN_DECAL);
    assert!(Object::by_id(d.clone(), PROP_CLASS_VISUAL_EFFECT).is_none());
    assert!(Object::by_id(d.clone(), PROP_CLASS_TERRAIN_DECAL).is_some());
    let plain = new_prop_occupant(0x1234_5678);
    assert!(Object::by_id(plain.clone(), PROP_CLASS_VISUAL_EFFECT).is_none());
}

// create_prop_prefers_create_instance wraps the class object in avenue's com::ComRc: avenue
// src/carved_tests/city_prop_manager_f13.rs since the split (step 3a).

/// A legacy message: the view filter change reaches `DoPostViewFilterChange` with `GetData2`.
#[test]
fn legacy_do_message_view_filter_change() {
    let pm = PropManager::new();
    let info: Option<Rc<ViewFilterInformation>> =
        Some(::av_lib::occupant_filter::DefaultOccupantFilter::default().into_rc()
            as Rc<dyn av_iface::OccupantFilterInterface>);
    let mut m = framework::message::StandardMessage::new(MSG_VIEW_FILTER_CHANGED);
    framework::Message2::set_data2(&mut m, &raw const info as u64);
    let m: Rc<dyn framework::Message2> = Rc::new(m);
    assert!(PropManagerInterface::do_message(&*pm, Some(&m)));
    let got = pm.view_filter.borrow().clone().expect("the new info");
    assert!(Rc::ptr_eq(&got, info.as_ref().unwrap()));
    // The same info again: no change; another type: nothing.
    assert!(PropManagerInterface::do_message(&*pm, Some(&m)));
    let other: Rc<dyn framework::Message2> = Rc::new(framework::message::StandardMessage::new(MSG_A6B79602));
    assert!(PropManagerInterface::do_message(&*pm, Some(&other)));
    assert!(Rc::ptr_eq(&pm.view_filter.borrow().clone().unwrap(), info.as_ref().unwrap()));
}

/// A carrier that is also a `framework::message2` Message2 keeps its `GetVoid1` object: a
/// `TextDecal` with fewer than 3 parameters creates nothing (and needs no terrain).
#[test]
fn legacy_do_message_text_decal_through_message2_face() {
    struct Dual(MessageRef);
    impl framework::Object for Dual {
        framework::interfaces! { Dual { dyn framework::message2::Message2 => |o| o.0.clone() } }
    }
    impl framework::Message2 for Dual {
        fn get_type(&self) -> u32 {
            self.0.get_type()
        }
        fn set_type(&mut self, _t: u32) {}
        fn get_data1(&self) -> u64 {
            0
        }
        fn get_data2(&self) -> u64 {
            0
        }
        fn get_data3(&self) -> u64 {
            0
        }
        fn set_data1(&mut self, _d: u64) {}
        fn set_data2(&mut self, _d: u64) {}
        fn set_data3(&mut self, _d: u64) {}
    }
    let params = ::av_lib::command::CommandParameterSet::new();
    params.set_parameter_count(2);
    let inner = StandardMessage::with_type(MSG_TEXT_DECAL);
    inner.set_unknown(Some(
        framework::concrete_slot::published::<dyn CommandParameterSetInterface>(params.clone()) as Rc<dyn Object>
    ));
    let m: Rc<dyn framework::Message2> = Rc::new(Dual(inner.clone()));
    // The carrier is also a message2: whoever builds such a carrier publishes its message2 role.
    framework::concrete_slot::publish_role_as(&m, &(inner as MessageRef));
    let pm = PropManager::new();
    assert!(PropManagerInterface::do_message(&*pm, Some(&m)));
    assert_eq!(params.get_parameter_count(), 2);
}

/// Behaviour: the `TextDecal` command reaches `DoMessage` as the command dispatcher's message, with its parameters carried in `GetVoid1`. With fewer than 3 parameters nothing is created and `DoMessage` returns true.
/// The dispatcher sets the parameter set on the message via `SetVoid1`, so the code reads `GetVoid1` and checks that `GetParameterCount` is at least 3.
/// Why: an earlier version read the `Object` slot, which the dispatcher message never sets, so every `TextDecal` command panicked.
#[test]
fn text_decal_through_the_command_dispatcher_message() {
    let params = ::av_lib::command::CommandParameterSet::new();
    params.set_parameter_count(2);
    let out = ::av_lib::command::CommandParameterSet::new();
    let m: MessageRef = ::av_lib::command::Message2CommandDispatcherMessage::with_sets(
        MSG_TEXT_DECAL,
        params.clone() as Rc<dyn CommandParameterSetInterface>,
        out as Rc<dyn CommandParameterSetInterface>,
    );
    let pm = PropManager::new();
    assert!(MessageTarget2Interface::do_message(&*pm, &m));
    assert_eq!(params.get_parameter_count(), 2);
}

/// `TextDecal` through a plain legacy message: no CommandParameterSetInterface (the original's
/// null `GetVoid1`).
#[test]
#[should_panic(expected = "GetVoid1 of TextDecal")]
fn legacy_do_message_text_decal_without_params_panics() {
    let pm = PropManager::new();
    let m: Rc<dyn framework::Message2> = Rc::new(framework::message::StandardMessage::new(MSG_TEXT_DECAL));
    PropManagerInterface::do_message(&*pm, Some(&m));
}
