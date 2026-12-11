//! Behaviour of `SLBuffer` that does not need the resource manager: its defaults, the key and path setters, the
//! early return of `load` for an already loaded buffer, and releasing the buffer on unload and drop.

use std::rc::Rc;

use av_iface::{EngineString, PersistResourceKey};
use av_lib::sl_buffer::SLBuffer;
use graphic::{BufferColorType, BufferInterface, PixelBuffer};

fn loaded() -> Rc<dyn BufferInterface> {
    let b: Rc<dyn BufferInterface> = PixelBuffer::new();
    assert!(b.init(2, 2, BufferColorType::new(9, 32)));
    b
}

/// A new buffer has nothing loaded, a zero key, an empty path, color type 1, and keeps the shared flag it was given.
#[test]
fn new_buffer_defaults() {
    for shared in [false, true] {
        let b = SLBuffer::new(shared);
        assert!(b.buffer.is_none());
        assert_eq!(b.key, PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
        assert_eq!(b.path.strlen(), 0);
        assert_eq!(b.color_type, 1);
        assert_eq!(b.flag, shared);
    }
}

/// The ID setter stores type, group and instance in that order, and the getter copies the whole key out.
#[test]
fn key_setters_and_getter_agree() {
    let mut b = SLBuffer::new(false);
    b.set_res_key_ids(0x856d_dbac, 0x4a, 0x1234);
    let mut out = PersistResourceKey { type_id: 9, group_id: 9, instance_id: 9 };
    b.get_res_key(&mut out);
    assert_eq!(out, PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x4a, instance_id: 0x1234 });

    let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    b.set_res_key(&key);
    b.get_res_key(&mut out);
    assert_eq!(out, key);
}

/// The path is copied: later changes to the source string do not reach the buffer, and a new path replaces the old.
#[test]
fn set_path_copies_and_replaces() {
    let mut b = SLBuffer::new(false);
    let mut src = EngineString::from_str("ui/terrain.png");
    b.set_path(&src);
    src = EngineString::from_str("changed");
    assert_eq!(src.as_str(), "changed");
    assert_eq!(b.path.as_str(), "ui/terrain.png");
    b.set_path(&EngineString::from_str("a.bmp"));
    assert_eq!(b.path.as_str(), "a.bmp");
    assert_eq!(b.path.strlen(), 5);
}

/// The color type setter stores the value as is, without validating it.
#[test]
fn set_color_type_stores_any_value() {
    let mut b = SLBuffer::new(false);
    for ct in [3, 9, 0, 0xffff_ffff] {
        b.set_color_type(ct);
        assert_eq!(b.color_type, ct);
    }
}

/// An unshared buffer that is already loaded reports success without reloading: the same buffer stays in place.
#[test]
fn load_keeps_an_already_loaded_unshared_buffer() {
    let mut b = SLBuffer::new(false);
    let img = loaded();
    b.buffer = Some(img.clone());
    b.set_res_key_ids(1, 2, 3);
    b.set_color_type(3);
    assert!(b.load());
    assert!(Rc::ptr_eq(b.buffer.as_ref().unwrap(), &img));
}

/// Unloading drops the buffer's reference and is harmless on an empty buffer; the key and path survive.
#[test]
fn unload_releases_the_buffer() {
    let mut b = SLBuffer::new(false);
    b.unload();
    assert!(b.buffer.is_none());

    let img = loaded();
    b.buffer = Some(img.clone());
    b.set_res_key_ids(4, 5, 6);
    b.set_path(&EngineString::from_str("x.png"));
    assert_eq!(Rc::strong_count(&img), 2);
    b.unload();
    assert!(b.buffer.is_none());
    assert_eq!(Rc::strong_count(&img), 1);
    assert_eq!(b.key, PersistResourceKey { type_id: 4, group_id: 5, instance_id: 6 });
    assert_eq!(b.path.as_str(), "x.png");
}

/// Dropping the wrapper releases its buffer.
#[test]
fn drop_releases_the_buffer() {
    let img = loaded();
    {
        let mut b = SLBuffer::new(true);
        b.buffer = Some(img.clone());
        assert_eq!(Rc::strong_count(&img), 2);
    }
    assert_eq!(Rc::strong_count(&img), 1);
}
