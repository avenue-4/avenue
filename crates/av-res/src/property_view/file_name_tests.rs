//! Resolves a record key to its file name by querying the DB segment for its directory-files interface and asking that interface for the name.
//! The editor shows this file name rather than the record's `G:T:I`.
use super::*;
use persist::iface::PersistDBSegmentDirectoryFiles;

struct Dir;

impl Object for Dir {
    framework::interfaces! { Dir {
        dyn PersistDBSegmentDirectoryFiles,
    } }
}

impl PersistDBSegmentDirectoryFiles for Dir {
    fn set_allowed_id_positions(&self, _: bool, _: bool) -> bool {
        true
    }
    fn path(&self) -> EngineString {
        EngineString::from_str("/Plugins/")
    }
    fn get_file_name_from_key(&self, key: &PersistResourceKey, out: &mut EngineString) -> bool {
        if key.instance_id != 7 {
            return false;
        }
        out.copy_from(&EngineString::from_str("park.SC4Lot"));
        true
    }
}

/// A segment that answers the interface gives slot 17's name for a key it has, and false
/// ("Missing Res Key") for one it does not; a segment that does not answer it is `NoInterface`.
#[test]
fn the_name_comes_from_the_directory_segments_slot_17() {
    let seg: Rc<dyn Object> = Rc::new(Dir);
    let key = |i| PersistResourceKey { type_id: 0x6534_284a, group_id: 0x10, instance_id: i };
    assert!(matches!(segment_key_name(&seg, &key(7)), ResKeyName::Found(n) if n == b"park.SC4Lot"));
    assert!(matches!(segment_key_name(&seg, &key(8)), ResKeyName::Missing));
    struct Plain;
    impl Object for Plain {}
    let plain: Rc<dyn Object> = Rc::new(Plain);
    assert!(matches!(segment_key_name(&plain, &key(7)), ResKeyName::NoInterface));
}
