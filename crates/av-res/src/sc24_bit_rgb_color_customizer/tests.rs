use super::*;

mod fake {}

#[test]
fn qi_ids() {
    let c = SC24BitRGBColorCustomizer::create();
    assert!(framework::Object::by_id(c.clone(), 0x873b785a).is_some());
    assert!(framework::Object::by_id(c.clone(), 0x273b784c).is_some());
    assert!(c.clone().by_id(1).is_some());
    assert!(c.clone().by_id(2).is_none());
}
