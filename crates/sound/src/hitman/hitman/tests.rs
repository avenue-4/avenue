use super::*;
use crate::{com, ids, rzutil::AppDirectory};

fn block(name: &str) -> Rc<HitTrackDataBlock> {
    let b = HitTrackDataBlock::new();
    b.set_filename(name);
    b
}

#[test]
fn unload_hit_file_compares_with_the_ddir_full_path() {
    com::reset_thread_registries();
    com::add_service(ids::SERVICE_FILESYSTEM, AppDirectory("/g/app/".to_string()));
    com::add_service::<String>(ids::SERVICE_FILESYSTEM, "/g/data/".to_string());
    let hm = HitMan::new();
    hm.register_track_data_block(block("s/a.hit"));
    assert_eq!(hm.track_data_blocks()[0].get_filename(), "/G/APP/S/A.HIT");
    // UnloadHitFile uses DDir(): "/G/DATA/S/A.HIT" matches nothing (sic), still true.
    assert!(hm.unload_hit_file("s/a.hit"));
    assert_eq!(hm.track_data_blocks().len(), 1);
    // Fullpath refuses a ".." that climbs to the root: the name is kept, no match.
    assert!(hm.unload_hit_file("../../g/app/s/a.hit"));
    assert_eq!(hm.track_data_blocks().len(), 1);
    // A name whose DDir full path equals the stored one is removed (case-insensitive).
    assert!(hm.unload_hit_file("../app/S/A.hit"));
    assert!(hm.track_data_blocks().is_empty());
    com::reset_thread_registries();
}

#[test]
fn unload_hit_file_removes_only_the_first_match() {
    com::reset_thread_registries();
    com::add_service(ids::SERVICE_FILESYSTEM, AppDirectory("/d/".to_string()));
    com::add_service::<String>(ids::SERVICE_FILESYSTEM, "/d/".to_string());
    let hm = HitMan::new();
    hm.register_track_data_block(block("x.hit"));
    hm.register_track_data_block(block("x.hit"));
    hm.register_track_data_block(block("y.hit"));
    let first_x = hm.track_data_blocks()[1].clone();
    assert!(hm.unload_hit_file("X.HIT"));
    // The list is pushed at the front: [y, x2, x1] -> x2 (the first match) is erased.
    let blocks = hm.track_data_blocks();
    let names: Vec<String> = blocks.iter().map(|b| b.get_filename()).collect();
    assert_eq!(names, vec!["/D/Y.HIT".to_string(), "/D/X.HIT".to_string()]);
    assert!(!Rc::ptr_eq(&blocks[1], &first_x));
    com::reset_thread_registries();
}
