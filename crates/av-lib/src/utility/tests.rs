use super::*;

// The popup-dialog safety check returns false if a button is pressed, if a modal dialog is open, or if there is no city. Otherwise it is safe only when the lock count is zero.
#[test]
fn popup_modal_dialogs_safe_branches() {
    struct Wm(bool);
    impl WinMgrUtil for Wm {
        fn flush_input_message_queue(&self) {}
        fn is_modal(&self) -> bool {
            self.0
        }
    }
    struct City(i32);
    impl CityLock for City {
        fn ui_get_lock_count(&self) -> i32 {
            self.0
        }
    }
    let up = |_vk: i32| 0i16;
    let right_down = |vk: i32| if vk == 2 { -0x8000i16 } else { 0 };
    let (free, modal) = (Wm(false), Wm(true));
    let (unlocked, locked) = (City(0), City(2));
    let s = |k: &'static dyn Fn(i32) -> i16, w: &'static Wm, c: Option<&'static City>| UtilityServices {
        get_key_state: Some(k),
        wm: Some(w),
        city: c.map(|c| c as &dyn CityLock),
        ..Default::default()
    };
    let (up, right_down): (&'static dyn Fn(i32) -> i16, &'static dyn Fn(i32) -> i16) =
        (Box::leak(Box::new(up)), Box::leak(Box::new(right_down)));
    let (free, modal): (&'static Wm, &'static Wm) = (Box::leak(Box::new(free)), Box::leak(Box::new(modal)));
    let (unlocked, locked): (&'static City, &'static City) =
        (Box::leak(Box::new(unlocked)), Box::leak(Box::new(locked)));
    assert!(get_popup_modal_dialogs_safe(&s(up, free, Some(unlocked))));
    assert!(!get_popup_modal_dialogs_safe(&s(right_down, free, Some(unlocked))));
    assert!(!get_popup_modal_dialogs_safe(&s(up, modal, Some(unlocked))));
    assert!(!get_popup_modal_dialogs_safe(&s(up, free, None)));
    assert!(!get_popup_modal_dialogs_safe(&s(up, free, Some(locked))));
}

// COM glue with no driver. The steps run in this order: open the DB record, query for an interface, create the COM instance, query for another interface, then set the DB serial record.
// On any failure the record is closed and the output is set to null.
mod resource_as_file {
    use super::super::*;
    use av_iface::prelude::RoleLookup;
    use av_iface::prelude::ctx;
    use av_iface::{IID_IGZ_PERSIST_DB_SERIAL_RECORD, VariantInterface};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    thread_local! { static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
    fn p(s: &str) {
        LOG.with(|l| l.borrow_mut().push(s.to_string()));
    }
    fn take() -> Vec<String> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }

    struct Rec {
        serial: bool,
    }
    impl Object for Rec {
        fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
            p(&format!("rec.QI {iid:#x}"));
            if iid == IID_IGZ_PERSIST_DB_SERIAL_RECORD && self.serial {
                Some(framework::answer!(dyn PersistDBSerialRecord, std::rc::Rc::clone(&self)))
            } else {
                None
            }
        }
    }
    impl PersistDBRecord for Rec {
        fn as_serial_record(self: std::rc::Rc<Self>) -> Option<std::rc::Rc<dyn av_iface::PersistDBSerialRecord>> {
            framework::Object::by_id(self, av_iface::IID_IGZ_PERSIST_DB_SERIAL_RECORD)?
                .role::<dyn av_iface::PersistDBSerialRecord>()
        }
        fn get_key(&self) -> PersistResourceKey {
            unreachable!()
        }
        fn close(&self) -> bool {
            p("rec.Close");
            true
        }
    }
    impl PersistDBSerialRecord for Rec {
        fn as_igz_persist_db_record(&self) -> Option<Rc<dyn PersistDBRecord>> {
            unreachable!()
        }
        fn get_field_uint8_ref(&self, _v: &mut u8) -> bool {
            unreachable!()
        }
        fn get_field_uint8(&self, _dst: &mut [u8], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_sint8(&self, _v: &mut i8) -> bool {
            unreachable!()
        }
        fn get_field_sint8_array(&self, _dst: &mut [i8], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_uint16(&self, _v: &mut u16) -> bool {
            unreachable!()
        }
        fn get_field_uint16_array(&self, _dst: &mut [u16], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_sint16(&self, _v: &mut i16) -> bool {
            unreachable!()
        }
        fn get_field_sint16_array(&self, _dst: &mut [i16], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_uint32(&self, _v: &mut u32) -> bool {
            unreachable!()
        }
        fn get_field_uint32_array(&self, _dst: &mut [u32], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_sint32(&self, _v: &mut i32) -> bool {
            unreachable!()
        }
        fn get_field_sint32_array(&self, _dst: &mut [i32], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_uint64(&self, _v: &mut u64) -> bool {
            unreachable!()
        }
        fn get_field_uint64_array(&self, _dst: &mut [u64], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_sint64(&self, _v: &mut i64) -> bool {
            unreachable!()
        }
        fn get_field_sint64_array(&self, _dst: &mut [i64], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_float32(&self, _v: &mut f32) -> bool {
            unreachable!()
        }
        fn get_field_float32_array(&self, _dst: &mut [f32], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_float64(&self, _v: &mut f64) -> bool {
            unreachable!()
        }
        fn get_field_float64_array(&self, _dst: &mut [f64], _count: u32) -> bool {
            unreachable!()
        }
        fn get_field_string(&self, _v: &mut EngineString) -> bool {
            unreachable!()
        }
        fn get_field_res_key(&self, _v: &mut PersistResourceKey) -> bool {
            unreachable!()
        }
        fn get_field_variant(&self, _v: &mut Option<Rc<dyn VariantInterface>>) -> bool {
            unreachable!()
        }
        fn get_field_void(&self, _dst: &mut [u8], _count: u32) -> bool {
            unreachable!()
        }
        fn set_field_uint8(&self, _v: u8) -> bool {
            unreachable!()
        }
        fn set_field_uint8_array(&self, _src: &[u8]) -> bool {
            unreachable!()
        }
        fn set_field_sint8(&self, _v: i8) -> bool {
            unreachable!()
        }
        fn set_field_sint8_array(&self, _src: &[i8]) -> bool {
            unreachable!()
        }
        fn set_field_uint16(&self, _v: u16) -> bool {
            unreachable!()
        }
        fn set_field_uint16_array(&self, _src: &[u16]) -> bool {
            unreachable!()
        }
        fn set_field_sint16(&self, _v: i16) -> bool {
            unreachable!()
        }
        fn set_field_sint16_array(&self, _src: &[i16]) -> bool {
            unreachable!()
        }
        fn set_field_uint32(&self, _v: u32) -> bool {
            unreachable!()
        }
        fn set_field_uint32_array(&self, _src: &[u32]) -> bool {
            unreachable!()
        }
        fn set_field_sint32(&self, _v: i32) -> bool {
            unreachable!()
        }
        fn set_field_sint32_array(&self, _src: &[i32]) -> bool {
            unreachable!()
        }
        fn set_field_uint64(&self, _v: u64) -> bool {
            unreachable!()
        }
        fn set_field_uint64_array(&self, _src: &[u64]) -> bool {
            unreachable!()
        }
        fn set_field_sint64(&self, _v: i64) -> bool {
            unreachable!()
        }
        fn set_field_sint64_array(&self, _src: &[i64]) -> bool {
            unreachable!()
        }
        fn set_field_float32(&self, _v: f32) -> bool {
            unreachable!()
        }
        fn set_field_float32_array(&self, _src: &[f32]) -> bool {
            unreachable!()
        }
        fn set_field_float64(&self, _v: f64) -> bool {
            unreachable!()
        }
        fn set_field_float64_array(&self, _src: &[f64]) -> bool {
            unreachable!()
        }
        fn set_field_string(&self, _v: &EngineString) -> bool {
            unreachable!()
        }
        fn set_field_res_key(&self, _v: &PersistResourceKey) -> bool {
            unreachable!()
        }
        fn set_field_variant(&self, _v: &dyn VariantInterface) -> bool {
            unreachable!()
        }
        fn set_field_void(&self, _src: &[u8]) -> bool {
            unreachable!()
        }
        fn get_size(&self) -> u32 {
            unreachable!()
        }
        fn set_size(&self, _size: u32) -> bool {
            unreachable!()
        }
        fn get_position(&self) -> u32 {
            unreachable!()
        }
        fn seek_absolute(&self, _pos: u32) -> bool {
            unreachable!()
        }
        fn seek_relative(&self, _delta: i32) -> bool {
            unreachable!()
        }
    }

    // What the test's COM class 0x0a32c0da does: whether CreateInstance succeeds and whether
    // the instance answers FileInterface.
    thread_local! { static CREATE: Cell<(bool, bool)> = const { Cell::new((false, false)) }; }

    struct Inst {
        file: bool,
    }
    impl Object for Inst {
        fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
            p(&format!("inst.QI {iid:#x}"));
            if iid == IID_IGZ_FILE && self.file {
                Some(framework::answer!(dyn framework::file::FileInterface, std::rc::Rc::clone(&self)))
            } else {
                None
            }
        }
    }
    impl framework::file::FileInterface for Inst {
        fn open(&self, _: i32, _: i32, _: i32) -> bool {
            unreachable!()
        }
        fn is_open(&self) -> bool {
            unreachable!()
        }
        fn close(&self) -> bool {
            unreachable!()
        }
        fn position(&self) -> i32 {
            unreachable!()
        }
        fn length(&self) -> u32 {
            unreachable!()
        }
        fn seek_to_begin(&self) -> i32 {
            unreachable!()
        }
        fn seek_to_relative_position(&self, _: i32) -> i32 {
            unreachable!()
        }
        fn seek_to_position(&self, _: u32) -> i32 {
            unreachable!()
        }
        fn read(&self, _: &mut [u8]) -> bool {
            unreachable!()
        }
        fn read_with_count(&self, _: &mut [u8], _: &mut u32) -> bool {
            unreachable!()
        }
        fn write(&self, _: &[u8]) -> bool {
            unreachable!()
        }
        fn exists(&self) -> bool {
            unreachable!()
        }
        fn get_path(&self) -> String {
            unreachable!()
        }
        fn set_path(&self, _: &str) {
            unreachable!()
        }
        fn get_open_modes(&self, _: &mut i32, _: &mut i32, _: &mut i32) -> bool {
            unreachable!()
        }
    }
    impl DBSerialRecordAsFileInterface for Inst {
        fn set_db_serial_record(&self, _rec: Option<Rc<dyn PersistDBSerialRecord>>) -> bool {
            p("inst.SetDBSerialRecord");
            true
        }
        fn get_db_serial_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
            unreachable!()
        }
        fn as_igz_file(&self) -> Option<Rc<dyn framework::ini::IniFileSource>> {
            unreachable!()
        }
    }
    /// The class getter of 0x0a32c0da (`AddCls` type 2): logs the `CreateInstance` and hands out
    /// an [`Inst`] as DBSerialRecordAsFileInterface, or nothing (`CreateInstance` false).
    // The class getter signature separates "no class" from "class answered with nothing".
    #[allow(clippy::option_option)]
    fn create_inst(iid: u32) -> Option<Option<Box<dyn Object>>> {
        p(&format!("com.CreateInstance {CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE:#x} {iid:#x}"));
        let (create, file) = CREATE.with(Cell::get);
        if !create || iid != IID_IGZ_DB_SERIAL_RECORD_AS_IGZ_FILE {
            return None;
        }
        let inst = Rc::new(Inst { file });
        Some(av_testkit::advisors::ClassObject::<dyn DBSerialRecordAsFileInterface>::boxed(inst))
    }

    fn run(open: bool, serial: bool, create: bool, file: bool) -> (bool, bool, Vec<String>) {
        let rm = av_iface::sl::FnResourceManager {
            open_db_record_rw: Some(Box::new(move |key, write| {
                p(&format!("rm.OpenDBRecord {:#x} {:#x} {:#x} {write}", key.type_id, key.group_id, key.instance_id));
                open.then(|| Rc::new(Rec { serial }) as Rc<dyn PersistDBRecord>)
            })),
            ..Default::default()
        };
        ctx().set_rm(Some(Rc::new(rm)));
        CREATE.with(|c| c.set((create, file)));
        let _fw = av_testkit::advisors::framework_with_class_getter(CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE, create_inst);
        let key = PersistResourceKey { type_id: 0, group_id: 0x8a5971c5, instance_id: 0x8a5993b9 };
        // Every failure path leaves the output null.
        let out = get_resource_file(&key, true);
        let r = out.is_some();
        let is_file = out.is_some();
        ctx().set_rm(None);
        (r, is_file, take())
    }

    #[test]
    fn get_resource_as_file_paths() {
        let open = "rm.OpenDBRecord 0x0 0x8a5971c5 0x8a5993b9 true";
        assert_eq!(run(false, true, true, true), (false, false, vec![open.to_string()]));
        assert_eq!(
            run(true, false, true, true),
            (false, false, vec![open.into(), "rec.QI 0xc56b8f08".into(), "rec.Close".into()])
        );
        assert_eq!(
            run(true, true, false, true),
            (
                false,
                false,
                vec![
                    open.into(),
                    "rec.QI 0xc56b8f08".into(),
                    "com.CreateInstance 0xa32c0da 0x8a32c0ac".into(),
                    "rec.Close".into()
                ]
            )
        );
        assert_eq!(
            run(true, true, true, false),
            (
                false,
                false,
                vec![
                    open.into(),
                    "rec.QI 0xc56b8f08".into(),
                    "com.CreateInstance 0xa32c0da 0x8a32c0ac".into(),
                    "inst.QI 0xe0203645".into(),
                    "rec.Close".into()
                ]
            )
        );
        assert_eq!(
            run(true, true, true, true),
            (
                true,
                true,
                vec![
                    open.into(),
                    "rec.QI 0xc56b8f08".into(),
                    "com.CreateInstance 0xa32c0da 0x8a32c0ac".into(),
                    "inst.QI 0xe0203645".into(),
                    "inst.SetDBSerialRecord".into()
                ]
            )
        );
    }
}

/// B0407 (port-only): `sc4_snapshot_scope` marks the thread as inside a region snapshot while `f`
/// runs, nested scopes included, so the terrain view can widen the thumbnail rows.
#[test]
fn snapshot_scope_depth_nests_and_unwinds() {
    assert!(!in_region_snapshot_scope());
    let mut seen = Vec::new();
    snapshot_scope(&mut || {
        seen.push(in_region_snapshot_scope());
        snapshot_scope(&mut || seen.push(in_region_snapshot_scope()));
        seen.push(in_region_snapshot_scope());
    });
    assert_eq!(seen, [true, true, true]);
    assert!(!in_region_snapshot_scope());
    let r = std::panic::catch_unwind(|| snapshot_scope(&mut || panic!("pass failed")));
    assert!(r.is_err());
    assert!(!in_region_snapshot_scope(), "the depth drops on unwind");
}
