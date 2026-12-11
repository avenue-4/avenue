//! Through the resource manager's interface, the segment is unregistered and pushed at the back of the deque, so the segments registered in front of it answer first.
use framework::cast::*;
use std::path::{Path, PathBuf};

use avenue::iface::{PersistResourceManagerInterface, ResourceKey, SegmentRef};
use avenue::res::{PackedFileSegment, ResourceManager};

const KEY: ResourceKey = ResourceKey { type_id: 0x1234_5678, group_id: 0x100, instance_id: 9 };

/// A DBPF 1.0 / index 7.0 with one record.
fn dbpf(record_bytes: &[u8]) -> Vec<u8> {
    let mut h = vec![0u8; 96];
    h[0..4].copy_from_slice(b"DBPF");
    let w = |h: &mut Vec<u8>, o: usize, v: u32| h[o..o + 4].copy_from_slice(&v.to_le_bytes());
    w(&mut h, 0x04, 1);
    w(&mut h, 0x20, 7);
    w(&mut h, 0x24, 1);
    w(&mut h, 0x28, 96 + record_bytes.len().trunc::<u32>());
    w(&mut h, 0x2c, 20);
    h.extend_from_slice(record_bytes);
    for v in [KEY.type_id, KEY.group_id, KEY.instance_id, 96, record_bytes.len().trunc::<u32>()] {
        h.extend_from_slice(&v.to_le_bytes());
    }
    h
}

fn packed(path: &Path) -> SegmentRef {
    let seg: SegmentRef = PackedFileSegment::new();
    assert!(seg.init() && seg.set_path(path.to_str().unwrap()) && seg.open(true, false));
    seg
}

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("avenue-f11-back-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn register_db_segment_back_puts_the_segment_last() {
    let d = dir();
    std::fs::write(d.join("a.dat"), dbpf(b"AAAA")).unwrap();
    std::fs::write(d.join("b.dat"), dbpf(b"BBBB")).unwrap();
    let (a, b) = (packed(&d.join("a.dat")), packed(&d.join("b.dat")));
    let rm = ResourceManager::new();
    let face: &dyn PersistResourceManagerInterface = &*rm;

    assert!(face.register_db_segment(a.clone()));
    // Back: b is asked after a.
    assert!(face.register_db_segment_back(b.clone()));
    assert_eq!(face.get_segment_count(), 2);
    assert_eq!(face.get_resource_data(&KEY).as_deref(), Some(&b"AAAA"[..]));
    assert!(std::rc::Rc::ptr_eq(&face.get_segment_by_index(1).unwrap(), &b));

    // Registered back again, a leaves the front (unregistered first, not duplicated).
    assert!(face.register_db_segment_back(a.clone()));
    assert_eq!(face.get_segment_count(), 2);
    assert_eq!(face.get_resource_data(&KEY).as_deref(), Some(&b"BBBB"[..]));
    assert!(std::rc::Rc::ptr_eq(&face.get_segment_by_index(0).unwrap(), &b));
    let _ = std::fs::remove_dir_all(&d);
}
