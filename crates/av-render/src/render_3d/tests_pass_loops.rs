//! Zone tint was not drawn: the pass loops redraw a model in the next pass when its Draw answers 2.
//! A cell texture model's Draw answers 2 at pass 0 for a combiner texture (spec combiner field not 0xff, which carries the zone tint in byte 3) and for a translucent one (alpha not 0xff).
//! The `draw_model` call folded that int into a bool, so 2 became 1 and the tint was never drawn.
use super::*;
use ::av_lib::lot_base_texture_occupant::CellTextureModelObject;

fn cell_model(rgba: [u8; 4], comb: u8) -> Rc<CellTextureModelObject> {
    let obj = CellTextureModelObject::new();
    {
        let mut m = obj.model.borrow_mut();
        m.spec.field_48 = rgba;
        m.spec.field_4c = [comb, 0xff];
        // The context's zoom and rotation are 0: no zoom-change update or vertex setup runs before
        // the mode test.
        m.zoom = 0;
        m.rotation = 0;
        m.texture = Some(Rc::new(av_iface::TextureBindingRef::standalone(vec![7])));
    }
    obj
}

#[test]
fn cell_texture_model_answer_2_reaches_the_pass_loop() {
    let dc = DrawContextRef(Rc::new(::av_scene3d::draw_context::DrawContext::new()));
    assert_eq!(dc.pass(), 0);
    // Zone tint: the zone drag colour with the display alpha, combiner 3.
    let tint: Rc<dyn ModelInstanceInterface> = cell_model([0x40, 0xc0, 0x40, 0x80], 3);
    assert_eq!(dc.draw_model(&tint, false), 2, "combiner texture at pass 0: draw me again");
    // Translucent lot texture (alpha != 0xff, no combiner).
    let translucent: Rc<dyn ModelInstanceInterface> = cell_model([0xff, 0xff, 0xff, 0x80], 0xff);
    assert_eq!(dc.draw_model(&translucent, false), 2);
    // The second-pass flag answers 1 without drawing.
    assert_eq!(dc.draw_model(&tint, true), 1);
}
