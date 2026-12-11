//! Sprite animation records (one sprite per zoom level, scaled between levels) and sprite
//! animation tables, read from bytes laid out as the readers expect: the type tag, then
//! little-endian words.

use std::rc::Rc;

use av_scene3d::animated_model::SpriteResourceSource;
use av_scene3d::res_sprite_anim::{ResSpriteAnimFactory, SpriteAnimResource};
use av_scene3d::sprite_anim::{
    IID_IGZ_PERSIST_RESOURCE, IID_IS3D_RES_SPRITE_ANIM_TABLE, ResSpriteAnim, ResSpriteAnimTable, TYPE_SPRITE_ANIM,
    TYPE_SPRITE_ANIM_TABLE, VIEWPORT_CELL_PIXEL_WIDTH,
};
use av_scene3d::texture_binding::TextureBindingFactoryInterface;
use framework::cast::*;
use persist::dbpf::TGI;

pub(crate) const INST: u32 = 0x1000;

fn key(type_id: u32, instance_id: u32) -> TGI {
    TGI { type_id, group_id: 0x00ab_cdef, instance_id }
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// An animation record: the tag, five header words, five sprite words and the frame count.
pub(crate) fn anim_record(header: [u32; 5], sprites: [u32; 5], frames: u32) -> Vec<u8> {
    let mut w = vec![TYPE_SPRITE_ANIM];
    w.extend(header);
    w.extend(sprites);
    w.push(frames);
    words(&w)
}

/// A table record: the tag and a body of `entries` entries (the count is the word at 0x1C).
pub(crate) fn table_record(entries: u32) -> Vec<u8> {
    let mut body = vec![0u8; ((entries.wrapping_sub(1)) * 8 + 40) as usize];
    body[0x1C..0x20].copy_from_slice(&entries.to_le_bytes());
    body[0] = 0xAA;
    let mut b = TYPE_SPRITE_ANIM_TABLE.to_le_bytes().to_vec();
    b.extend(body);
    b
}

fn read(sprites: [u32; 5]) -> ResSpriteAnim {
    ResSpriteAnim::read(key(TYPE_SPRITE_ANIM, INST), &anim_record([1, 2, 3, 4, 5], sprites, 12))
        .expect("a valid record")
}

/// The record keeps its key, header and frame count; zooms 1 and 2 always take the record's own
/// instance, whatever the file says.
/// Why: the two farthest zooms draw the record's own sprite.
#[test]
fn a_record_reads_its_header_frames_and_own_low_zooms() {
    let a = read([0xDEAD, 0xBEEF, 0x2000, 0x2000, 0x3000]);
    assert_eq!(a.key, key(TYPE_SPRITE_ANIM, INST));
    assert_eq!(a.header, [1, 2, 3, 4, 5]);
    assert_eq!(a.frame_count, 12);
    assert_eq!(a.sprites, [INST, INST, 0x2000, 0x2000, 0x3000]);
}

/// Each new sprite (from zoom 5 down) has scale 1; a zoom that repeats the next higher zoom's
/// sprite reuses it, scaled by the ratio of the viewport cell widths.
/// Why: a missing zoom level is drawn by shrinking the closer level's sprite.
#[test]
fn repeated_sprites_are_scaled_by_the_cell_width_ratio() {
    let a = read([0, 0, 0x2000, 0x2000, 0x3000]);
    let w = VIEWPORT_CELL_PIXEL_WIDTH.map(|v| v.to_f32_lossy());
    assert_eq!(a.scales, [w[0] / w[1], 1.0, w[2] / w[3], 1.0, 1.0]);
    assert_eq!(a.scales[0], 0.5);
}

/// A sprite word below the record's instance is relative and gets the instance added.
/// Why: records may store their sprites as offsets from themselves.
#[test]
fn relative_sprite_ids_get_the_instance_added() {
    let a = read([0, 0, 0x10, 0x2000, 0x0FFF]);
    assert_eq!(a.sprites, [INST, INST, INST + 0x10, 0x2000, INST + 0x0FFF]);
}

/// When zoom 5 is the record itself, every zoom from 1 up that is the record takes the last
/// different sprite below it, scaled from that sprite's zoom.
/// Why: a record that only has a far sprite still draws something at the close zooms.
#[test]
fn a_self_referencing_close_zoom_borrows_the_last_other_sprite() {
    let a = read([0, 0, 0x2000, INST, INST]);
    assert_eq!(a.sprites, [INST, INST, 0x2000, 0x2000, 0x2000]);
    let w = VIEWPORT_CELL_PIXEL_WIDTH.map(|v| v.to_f32_lossy());
    assert_eq!(a.scales, [0.5, 1.0, 1.0, w[3] / w[2], w[4] / w[2]]);
}

/// The viewport cell widths of the five zooms.
/// Why: these widths are the scale ratios between zoom levels.
#[test]
fn the_viewport_cell_widths_double_per_zoom() {
    assert_eq!(VIEWPORT_CELL_PIXEL_WIDTH, [8, 16, 32, 73, 146]);
}

/// A record whose key is another type, whose tag is wrong, or that is cut anywhere is refused.
/// Why: corrupt custom content must not produce a half-read animation.
#[test]
fn foreign_and_truncated_records_are_refused() {
    let good = anim_record([1, 2, 3, 4, 5], [0, 0, 0x2000, 0x2000, 0x3000], 12);
    let k = key(TYPE_SPRITE_ANIM, INST);
    assert!(ResSpriteAnim::read(k, &good).is_some());
    assert!(ResSpriteAnim::read(key(TYPE_SPRITE_ANIM_TABLE, INST), &good).is_none());
    let mut bad_tag = good.clone();
    bad_tag[0] ^= 1;
    assert!(ResSpriteAnim::read(k, &bad_tag).is_none());
    for cut in [0, 3, 4, 20, 24, 40, 44, 47] {
        assert!(ResSpriteAnim::read(k, &good[..cut]).is_none(), "cut at {cut}");
    }
    let mut longer = good.clone();
    longer.extend([0xFF; 8]);
    assert_eq!(ResSpriteAnim::read(k, &longer), ResSpriteAnim::read(k, &good), "trailing bytes are ignored");
}

/// With instance 0 and no sprite at all the record is refused.
/// Why: an animation with nothing to draw is no animation.
#[test]
fn a_record_without_any_sprite_is_refused() {
    let r = anim_record([0; 5], [0; 5], 1);
    assert!(ResSpriteAnim::read(key(TYPE_SPRITE_ANIM, 0), &r).is_none());
}

/// The empty animation is all zero; `data` is the animation itself.
/// Why: the factory creates this before the serial read fills it.
#[test]
fn the_empty_animation_is_zeroed() {
    let a = ResSpriteAnim::empty();
    assert_eq!(a.key, TGI { type_id: 0, group_id: 0, instance_id: 0 });
    assert_eq!((a.header, a.sprites, a.scales, a.frame_count), ([0; 5], [0; 5], [0.0; 5], 0));
    assert!(std::ptr::eq(a.data(), &a));
}

/// The animation answers its own type, the persist-resource interface and 1; the table answers
/// its own interface, the persist-resource interface and 1; neither answers the other's.
/// Why: the resource manager hands these out by interface.
#[test]
fn query_interface_answers_own_and_persist_ids() {
    let a = ResSpriteAnim::empty();
    for iid in [TYPE_SPRITE_ANIM, IID_IGZ_PERSIST_RESOURCE, 1] {
        assert!(a.query_interface(iid), "{iid:#x}");
    }
    assert!(!a.query_interface(IID_IS3D_RES_SPRITE_ANIM_TABLE));
    assert!(!a.query_interface(0));
    let t = ResSpriteAnimTable::read(key(TYPE_SPRITE_ANIM_TABLE, 1), &table_record(1)).unwrap();
    for iid in [IID_IS3D_RES_SPRITE_ANIM_TABLE, IID_IGZ_PERSIST_RESOURCE, 1] {
        assert!(t.query_interface(iid), "{iid:#x}");
    }
    assert!(!t.query_interface(TYPE_SPRITE_ANIM));
}

/// A table is valid when its body (after the tag) is `(entries - 1) * 8 + 40` bytes; the body is
/// kept raw and its entry count is the word at 0x1C.
/// Why: the sprite draw indexes the entries straight out of this body.
#[test]
fn a_table_is_valid_when_its_size_matches_its_entries() {
    for entries in [1, 2, 9] {
        let r = table_record(entries);
        let t = ResSpriteAnimTable::read(key(TYPE_SPRITE_ANIM_TABLE, 5), &r).expect("a valid table");
        assert_eq!(t.entries(), entries);
        assert_eq!(t.table(), &r[4..]);
        assert_eq!(t.table()[0], 0xAA);
        assert_eq!(t.key, key(TYPE_SPRITE_ANIM_TABLE, 5));
    }
}

/// A table of another type, with a wrong tag, a size that does not match, zero entries, or too
/// short to hold the count is refused.
/// Why: the entry count drives reads into the body; a mismatch would read past it.
#[test]
fn malformed_tables_are_refused() {
    let k = key(TYPE_SPRITE_ANIM_TABLE, 5);
    let good = table_record(2);
    assert!(ResSpriteAnimTable::read(key(TYPE_SPRITE_ANIM, 5), &good).is_none());
    let mut bad_tag = good.clone();
    bad_tag[3] = 0;
    assert!(ResSpriteAnimTable::read(k, &bad_tag).is_none());
    let mut longer = good.clone();
    longer.push(0);
    assert!(ResSpriteAnimTable::read(k, &longer).is_none());
    assert!(ResSpriteAnimTable::read(k, &good[..good.len() - 1]).is_none());
    let mut zero = good.clone();
    zero[4 + 0x1C..4 + 0x20].copy_from_slice(&0u32.to_le_bytes());
    assert!(ResSpriteAnimTable::read(k, &zero).is_none(), "zero entries wraps to a huge size");
    assert!(ResSpriteAnimTable::read(k, &good[..20]).is_none());
    assert!(ResSpriteAnimTable::read(k, &[]).is_none());
}

/// The factory creates an empty animation or table for their types and accepted interfaces, and
/// nothing otherwise; its serial read dispatches on the key's type and never writes.
/// Why: the resource manager creates and fills sprite resources through this factory.
#[test]
fn the_factory_creates_and_reads_by_type() {
    let f = ResSpriteAnimFactory::new();
    assert!(matches!(f.create_instance(TYPE_SPRITE_ANIM, TYPE_SPRITE_ANIM), Some(SpriteAnimResource::Anim(_))));
    assert!(matches!(f.create_instance(TYPE_SPRITE_ANIM, 1), Some(SpriteAnimResource::Anim(_))));
    assert!(f.create_instance(TYPE_SPRITE_ANIM, IID_IS3D_RES_SPRITE_ANIM_TABLE).is_none());
    assert!(matches!(
        f.create_instance(TYPE_SPRITE_ANIM_TABLE, IID_IGZ_PERSIST_RESOURCE),
        Some(SpriteAnimResource::Table(_))
    ));
    assert!(f.create_instance(TYPE_SPRITE_ANIM_TABLE, TYPE_SPRITE_ANIM).is_none());
    assert!(f.create_instance(0x1234, 1).is_none());
    let rec = anim_record([0; 5], [0, 0, 0x2000, 0x2000, 0x3000], 3);
    let Some(SpriteAnimResource::Anim(a)) = f.serial_read(key(TYPE_SPRITE_ANIM, INST), &rec) else {
        panic!("an animation")
    };
    assert_eq!(a.frame_count, 3);
    assert!(matches!(
        f.serial_read(key(TYPE_SPRITE_ANIM_TABLE, 1), &table_record(1)),
        Some(SpriteAnimResource::Table(_))
    ));
    assert!(f.serial_read(key(0x1234, 1), &rec).is_none());
    assert!(!f.serial_write(&SpriteAnimResource::Anim(a)));
}

/// A source that has no table for any zoom.
struct NoTables;

impl SpriteResourceSource for NoTables {
    fn get_sprite_anim(&self, _key: &TGI) -> Option<Rc<ResSpriteAnim>> {
        None
    }
    fn get_sprite_anim_table(&self, _key: &TGI) -> Option<Rc<ResSpriteAnimTable>> {
        None
    }
    fn texture_binding_factory(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>> {
        None
    }
}

/// Without the zoom tables the sprite instance does not load and no instance is handed out.
/// Why: a sprite with no tables cannot be drawn at any angle.
#[test]
fn a_model_instance_needs_the_zoom_tables() {
    let a = Rc::new(read([0, 0, 0x2000, 0x2000, 0x3000]));
    assert!(ResSpriteAnim::get_model_instance(&a, &NoTables).is_none());
    assert_eq!(Rc::strong_count(&a), 1, "the failed instance gives the animation back");
}
