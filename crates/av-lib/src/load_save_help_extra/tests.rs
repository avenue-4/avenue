// Glue over virtual calls. It opens the record, queries for a secondary interface, fetches the field string through it, releases that interface, closes the record, and releases the record. If opening fails, it returns immediately without touching the record.
mod read_string_record {
    use super::super::*;
    use av_iface::prelude::RoleLookup;
    use av_iface::{
        IID_IGZ_PERSIST_DB_SERIAL_RECORD, Object, PersistDBRecord, PersistResourceKey, PersistResourceKeyFilter,
        PersistResourceKeyListInterface, VariantInterface,
    };
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::rc::Rc;

    thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });
    fn log(s: &str) {
        LOG.with(|l| l.borrow_mut().push(s.to_string()));
    }
    fn take_log() -> Vec<String> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }

    struct Rec {
        serial: bool,
        string_ok: bool,
    }
    impl Object for Rec {
        fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
            log(&format!("qi {iid:x}"));
            if iid == IID_IGZ_PERSIST_DB_SERIAL_RECORD && self.serial {
                Some(framework::answer!(dyn av_iface::PersistDBSerialRecord, std::rc::Rc::clone(&self)))
            } else {
                None
            }
        }
        // AddRef / Release / RefCount kept as written: they do more than count (a forward
        // to a base, a last-release action, a fake that logs the call)
        fn count_op(&self, op: framework::refcount::Op) -> u32 {
            match op {
                framework::refcount::Op::Release => {
                    log("release");
                    1
                }
                framework::refcount::Op::AddRef | framework::refcount::Op::Get => 1,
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
            log("rec.close");
            true
        }
    }
    impl av_iface::PersistDBSerialRecord for Rec {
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
        fn get_field_string(&self, v: &mut EngineString) -> bool {
            log("ser.get_field_string");
            *v = EngineString::from_str("abc");
            self.string_ok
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

    struct Seg {
        open_ok: bool,
        rec: Rc<Rec>,
    }
    impl Object for Seg {}
    impl PersistDBSegment for Seg {
        fn open_record(&self, key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>> {
            log(&format!("open {:x} {:x} {:x} {mode}", key.type_id, key.group_id, key.instance_id));
            self.open_ok.then(|| self.rec.clone() as Rc<dyn PersistDBRecord>)
        }
        fn init(&self) -> bool {
            unreachable!()
        }
        fn shutdown(&self) -> bool {
            unreachable!()
        }
        fn open(&self, _read_only: bool, _create_if_missing: bool) -> bool {
            unreachable!()
        }
        fn is_open(&self) -> bool {
            unreachable!()
        }
        fn close(&self) -> u32 {
            unreachable!()
        }
        fn flush(&self) -> bool {
            unreachable!()
        }
        fn get_path(&self, _out_path: &mut EngineString) {
            unreachable!()
        }
        fn set_path(&self, _path: &EngineString) -> u32 {
            unreachable!()
        }
        fn lock(&self) -> bool {
            unreachable!()
        }
        fn unlock(&self) -> bool {
            unreachable!()
        }
        fn get_segment_id(&self) -> u32 {
            unreachable!()
        }
        fn set_segment_id(&self, _segment_id: u32) -> bool {
            unreachable!()
        }
        fn get_record_count(&self, _filter: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32 {
            unreachable!()
        }
        fn get_resource_key_list(
            &self,
            _out_list: Option<&Rc<dyn PersistResourceKeyListInterface>>,
            _filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
        ) -> u32 {
            unreachable!()
        }
        fn get_resource_key_list_2(&self, _out_list: &dyn PersistResourceKeyListInterface) -> bool {
            unreachable!()
        }
        fn test_for_record(&self, _key: &PersistResourceKey) -> u32 {
            unreachable!()
        }
        fn get_record_size(&self, _key: &PersistResourceKey) -> u32 {
            unreachable!()
        }
        fn create_new_record(&self, _key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
            unreachable!()
        }
        fn close_record(&self, _record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
            unreachable!()
        }
        fn close_record_2(&self, _record_handle: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
            unreachable!()
        }
        fn abort_record(&self, _record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
            unreachable!()
        }
        fn abort_record_2(&self, _record_handle: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
            unreachable!()
        }
        fn delete_record(&self, _key: &PersistResourceKey) -> u32 {
            unreachable!()
        }
        fn read_record(&self, _key: &PersistResourceKey, _buffer: *mut c_void, _size: &mut u32) -> u32 {
            unreachable!()
        }
        fn write_record(&self, _key: &PersistResourceKey, _buffer: *mut c_void, _size: u32) -> u32 {
            unreachable!()
        }
        fn init_2(&self, _type_id: u32, _dir: Option<&EngineString>, _force: bool) -> bool {
            unreachable!()
        }
    }

    fn run(open_ok: bool, serial: bool, string_ok: bool) -> (bool, String, Vec<String>) {
        let rec = Rc::new(Rec { serial, string_ok });
        let seg = Seg { open_ok, rec };
        take_log();
        let mut out = EngineString::from_str("old");
        let r = load_string_record(&seg, 0x8a5e2f6b, 7, &mut out);
        (r, out.as_str().to_string(), take_log())
    }

    #[test]
    fn open_fails() {
        let (r, s, l) = run(false, true, true);
        assert!(!r);
        assert_eq!(s, "old");
        assert_eq!(l, ["open 2026960b 8a5e2f6b 7 1"]);
    }

    #[test]
    fn no_serial_interface() {
        let (r, s, l) = run(true, false, true);
        assert!(!r);
        assert_eq!(s, "old");
        assert_eq!(l, ["open 2026960b 8a5e2f6b 7 1", "qi c56b8f08", "rec.close", "release"]);
    }

    #[test]
    fn reads_string() {
        for ok in [true, false] {
            let (r, s, l) = run(true, true, ok);
            assert_eq!(r, ok);
            assert_eq!(s, "abc");
            assert_eq!(
                l,
                [
                    "open 2026960b 8a5e2f6b 7 1",
                    "qi c56b8f08",
                    "ser.get_field_string",
                    "release",
                    "rec.close",
                    "release"
                ]
            );
        }
    }
}
