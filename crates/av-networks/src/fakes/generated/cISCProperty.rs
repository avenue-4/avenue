// Recording fake of the `ISCProperty` interface that logs calls and returns canned values.
// Use: `let f = FakePropertyInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_ciscproperty; struct FakePropertyInterface: dyn av_iface::PropertyInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "GetPropertyID", "SetPropertyID", "GetPropertyValue", "GetPropertyValue_2", "SetPropertyValue", "Write", "Read"];
    iid Some(0x452160ec);
    impl av_iface::PropertyInterface {
        3 fn get_property_id() -> u32 [] |v| v.int() as u32;
        4 fn set_property_id(p0: u32) [Arg::Int(u64::from(p0), 4)];
        5 fn get_property_value() -> Rc<dyn VariantInterface> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<dyn VariantInterface>>::new(v, "cISCProperty::GetPropertyValue")).value();
        6 fn get_property_value_mut() -> Rc<dyn VariantInterface> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<dyn VariantInterface>>::new(v, "cISCProperty::GetPropertyValue_2")).value();
        7 fn set_property_value(p0: &dyn VariantInterface) -> bool [Arg::Ptr(crate::fakes::addr(p0))] |v| v.int() as u8 != 0;
        8 fn write(p0: &dyn OStream) -> bool [Arg::Ptr(crate::fakes::addr(p0))] |v| v.int() as u8 != 0;
        9 fn read(p0: &dyn IStream) -> bool [Arg::Ptr(crate::fakes::addr(p0))] |v| v.int() as u8 != 0;
    }
}
