use super::*;

#[test]
fn r_o0_02_serial_dispatch() {
    // The type check decides the result; an unknown type returns false without reading the data.
    let f = ResSpriteAnimFactory::new();
    let key = TGI { type_id: 0x1234, group_id: 0, instance_id: 0 };
    assert!(f.serial_read(key, &TYPE_SPRITE_ANIM.to_le_bytes()).is_none());
    let a = SpriteAnimResource::Anim(Rc::new(ResSpriteAnim::empty()));
    assert!(!f.serial_write(&a));
}
