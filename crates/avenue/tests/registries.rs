//! Tests for the small app registries. Drivers and fixtures live in the registries fixture directory.
//! Setting `ORACLE_BLESS=1` rewrites the recorded expectations.

mod common;

mod fm {
    use std::cell::RefCell;
    use std::fmt::Write as _;
    use std::rc::Rc;

    use avenue::iface::{PersistResourceManagerInterface, ResourceKey, SegmentRef};

    /// spRM stand-in: logs `OpenDBRecord` like the driver's stub handler, and
    /// answers from a `persist::PersistResourceManager` when one is given.
    pub struct LogRm {
        pub log: RefCell<String>,
        pub data: Option<persist::resource::PersistResourceManager>,
        /// In-memory records, asked first.
        pub mem: Vec<(ResourceKey, Vec<u8>)>,
    }
    impl PersistResourceManagerInterface for LogRm {
        fn get_resource_data(&self, k: &ResourceKey) -> Option<Vec<u8>> {
            writeln!(
                self.log.borrow_mut(),
                "rm.OpenDBRecord {:08x} {:08x} {:08x} 0",
                k.type_id,
                k.group_id,
                k.instance_id
            )
            .unwrap();
            if let Some((_, d)) = self.mem.iter().find(|(m, _)| m == k) {
                return Some(d.clone());
            }
            self.data.as_ref()?.get_resource(k).ok()
        }
        fn test_for_key(&self, _: &ResourceKey) -> bool {
            unimplemented!()
        }
        fn get_resource_key_list(&self, _: Option<u32>) -> Vec<ResourceKey> {
            unimplemented!()
        }
        fn register_object_factory(
            &self,
            _: u32,
            _: u32,
            _: Option<&std::rc::Rc<dyn persist::iface::PersistResourceFactory>>,
        ) -> bool {
            unimplemented!()
        }
        fn find_object_factory(&self, _: u32) -> Option<u32> {
            unimplemented!()
        }
        fn register_db_segment(&self, _: SegmentRef) -> bool {
            unimplemented!()
        }
        fn register_db_segment_back(&self, _: SegmentRef) -> bool {
            unimplemented!()
        }
        fn unregister_db_segment(&self, _: &SegmentRef) -> bool {
            unimplemented!()
        }
        fn get_segment_count(&self) -> u32 {
            unimplemented!()
        }
        fn get_segment_by_index(&self, _: u32) -> Option<SegmentRef> {
            unimplemented!()
        }
        fn force_garbage_collection(&self) -> bool {
            unimplemented!()
        }
    }

    pub fn with_rm(prm: Option<persist::resource::PersistResourceManager>) -> Rc<LogRm> {
        with_mem(prm, vec![])
    }
    pub fn with_mem(
        persist_data: Option<persist::resource::PersistResourceManager>,
        mem: Vec<(ResourceKey, Vec<u8>)>,
    ) -> Rc<LogRm> {
        let rm = Rc::new(LogRm { log: RefCell::new(String::new()), data: persist_data, mem });
        let dynrm: Rc<dyn PersistResourceManagerInterface> = rm.clone();
        avenue::sl::update(|g| g.rm = Some(dynrm));
        rm
    }
}

/// The real `GameData` (EP1.dat and `SimCity`_*.dat through a
/// `persist::PersistResourceManager)`: installed packs and enabled features.
/// `EnableFeatures` on INI text is covered by `feature_manager_enable_rules`.
#[test]
fn feature_manager_game_data() {
    let Some(gd) = common::game_data_dir() else { return };
    let mut prm = persist::resource::PersistResourceManager::new();
    for f in ["SimCity_1.dat", "SimCity_2.dat", "SimCity_3.dat", "SimCity_4.dat", "SimCity_5.dat", "EP1.dat"] {
        prm.load_archive_from_path(&gd.join(f)).unwrap();
    }
    let _rm = fm::with_rm(Some(prm));
    let fmgr = avenue::feature_manager::FeatureManager::new();
    assert!(fmgr.init());
    let mask = avenue::feature_manager::FeatureManager::expansion_mask();
    let feats = avenue::feature_manager::FeatureManager::enabled_features();
    // Only EP1.dat has a record (instance 0x2b563701): comments and an empty
    // "[Features]" section ("Features are disabled by default"), so pack 1 is
    // installed and no feature is on.
    assert_eq!((mask, fmgr.get_current_expansion_pack(), feats), (1, 1, vec![]));
    assert!(fmgr.is_expansion_pack_installed(1) && !fmgr.is_expansion_pack_installed(2));
    avenue::feature_manager::FeatureManager::static_shutdown();
    avenue::sl::clear();
}

/// Parsing rules for `EnableFeatures`: a value with a "0x" prefix, or with a hex letter before any non-digit character, is read as hexadecimal.
/// The value "off" in any case erases the setting.
#[test]
fn feature_manager_enable_rules() {
    use avenue::feature_manager::convert_to_uint_ptr_a as cv;
    assert_eq!((cv("0x1A"), cv("12"), cv("1a"), cv("12 a"), cv("abc")), (0x1a, 12, 0x1a, 12, 0xabc));
    let k = |i: u32| avenue::iface::ResourceKey { type_id: 0, group_id: 0x8a5971c5, instance_id: 0x2b563701 + i };
    let mem = vec![
        (k(0), b"[Features]\r\n0x10 = on\r\n20=ON\r\n0x30 = off\r\n[Other]\r\n0x40=on\r\n".to_vec()),
        (k(3), b"; later pack\r\n[features]\r\n0x10 = Off\r\n0x30=yes\r\n".to_vec()),
    ];
    let _rm = fm::with_mem(None, mem);
    let fmgr = avenue::feature_manager::FeatureManager::new();
    fmgr.init();
    use avenue::feature_manager::FeatureManager as F;
    assert_eq!((F::expansion_mask(), fmgr.get_current_expansion_pack()), (0b1001, 4));
    assert_eq!(F::enabled_features(), vec![20, 0x30]);
    assert!(fmgr.is_feature_enabled(0x30) && !fmgr.is_feature_enabled(0x10) && !fmgr.is_feature_enabled(0x40));
    F::static_shutdown();
    avenue::sl::clear();
}
