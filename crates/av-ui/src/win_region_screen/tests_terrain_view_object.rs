//! The regional terrain view implements the 3D view-object interface. A variant built from a string is passed through `SetParameter` in `ProcessCommand`.
use super::*;

/// The log of the three `DrawContext` calls that Update makes.
#[derive(Default)]
struct Dc(RefCell<Vec<String>>);
impl RegionalTerrainDrawContext for Dc {
    fn set_render_state(&self, s: &::av_scene3d::packed_render_state::PackedRenderStateBits) {
        self.0.borrow_mut().push(format!("rs {:08x} {:08x}", s.state, s.mask));
    }
    unsafe fn set_vertex_buffer(&self, format: u32, count: u32, vertices: *const u8) {
        // The buffer is u32-aligned by the contract below.
        #[allow(clippy::cast_ptr_alignment)]
        // SAFETY: `set_vertex_buffer`'s contract: `data` holds `count` vertices of 16 bytes (4 u32 each) and is alive during the call; the buffer is u32-aligned.
        let v = unsafe { std::slice::from_raw_parts(vertices.cast::<u32>(), count as usize * 4) };
        let w: Vec<String> = v.iter().map(|x| format!("{x:08x}")).collect();
        self.0.borrow_mut().push(format!("vb {format} {count} {}", w.join(" ")));
    }
    fn draw_prims(&self, prim: u32, first: i32, count: i32) {
        self.0.borrow_mut().push(format!("dp {prim} {first} {count}"));
    }
}
impl RegionalTerrainDrawContext for Rc<Dc> {
    fn set_render_state(&self, s: &::av_scene3d::packed_render_state::PackedRenderStateBits) {
        (**self).set_render_state(s);
    }
    unsafe fn set_vertex_buffer(&self, format: u32, count: u32, vertices: *const u8) {
        // SAFETY: forwards this method's own contract to the wrapped context.
        unsafe { (**self).set_vertex_buffer(format, count, vertices) }
    }
    fn draw_prims(&self, prim: u32, first: i32, count: i32) {
        (**self).draw_prims(prim, first, count);
    }
}

#[test]
fn terrain_view_object_qi_and_refcount() {
    let tv = regional_terrain_view_object();
    // The query-interface lookup answers only interface ID 1.
    assert!(Rc::clone(&tv).by_id(1).is_some());
    assert!(Rc::clone(&tv).by_id(IID_VIEW_OBJECT3_D).is_none());
    assert!(Rc::clone(&tv).by_id(0xdead_beef).is_none());
    let u = framework::object::RoleLookup::role::<dyn Object>(&tv).expect("IID 1");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&u), Rc::as_ptr(&tv)));
    // Reference counting uses the base unknown defaults: AddRef increments the count, and Release runs the deleting destructor with no other action once the count drops below 2.
    // The class is not listed in COUNTED_CLASSES, so the tests assert no reference count.
}

#[test]
fn terrain_view_object_pick_is_false() {
    let tv = regional_terrain_view_object();
    let a = Vector3 { x: 1.0, y: 2.0, z: 3.0 };
    let mut hit = [7.0f32; 3];
    let ctx = ::av_scene3d::draw_context::DrawContext::new();
    assert!(!tv.pick(&a, &a, Some(&ctx), Some(&mut hit)));
    assert!(!tv.pick(&a, &a, None, None));
    assert_eq!(hit, [7.0; 3]);
}

#[test]
fn terrain_view_update_with_the_draw_calls() {
    let tm = RegionalTerrainMap::new(256.0, 0.0, 48, 32, 49, 64.0);
    let tv = RegionalTerrainView::new();
    let dc = Rc::new(Dc::default());
    assert!(tv.update_with(&dc, &*tm));
    let log = dc.0.borrow().clone();
    let rs = RegionalTerrainView::new().render_state;
    let h = 256.0f32.to_bits();
    let (x, z) = ((64.0f32 * 48.0).to_bits(), (64.0f32 * 32.0).to_bits());
    assert_eq!(log.len(), 3);
    assert_eq!(log[0], format!("rs {:08x} {:08x}", rs.state, rs.mask));
    assert_eq!(
        log[1],
        format!(
            "vb 1 4 00000000 {h:08x} 00000000 ff400000 00000000 {h:08x} {z:08x} ff400000 \
                 {x:08x} {h:08x} {z:08x} ff400000 {x:08x} {h:08x} 00000000 ff400000"
        )
    );
    assert_eq!(log[2], "dp 6 0 4");
}

#[test]
#[should_panic(expected = "SL::spTerrainMap")]
fn terrain_view_object_update_without_terrain_map_panics() {
    // The original does not test the spTerrainMap (null falls through).
    av_iface::prelude::ctx().set_terrain_map(None);
    let tv = regional_terrain_view_object();
    let ctx = ::av_scene3d::draw_context::DrawContext::new();
    tv.update(&ctx);
}

#[test]
fn set_parameter_string_stores_rz_char_array() {
    let ps = ::av_lib::command::CommandParameterSet::new();
    set_parameter_string(&*ps, 0, &EngineString::from_str("New City"));
    let v = ps.get_parameter(0).expect("parameter 0");
    // A reference-counted array of `Char` elements (type 0x800e), sized to the string length.
    assert_eq!(v.get_type(), 0x800e);
    assert_eq!(v.get_count(), 8);
    let mut out = EngineString::new();
    v.get_val_string(&mut out);
    assert_eq!(out.as_str(), "New City");
    // The same position is overwritten (SetParameter: map[id] = v).
    set_parameter_string(&*ps, 0, &EngineString::from_str("Ab"));
    let v = ps.get_parameter(0).expect("parameter 0");
    assert_eq!(v.get_count(), 2);
    let mut out = EngineString::new();
    v.get_val_string(&mut out);
    assert_eq!(out.as_str(), "Ab");
    assert_eq!(ps.get_parameter_count(), 1);
}

#[test]
fn set_parameter_string_empty_name() {
    let ps = ::av_lib::command::CommandParameterSet::new();
    set_parameter_string(&*ps, 3, &EngineString::new());
    let v = ps.get_parameter(3).expect("parameter 3");
    assert_eq!(v.get_type(), 0x800e);
    assert_eq!(v.get_count(), 0);
    let mut out = EngineString::from_str("x");
    v.get_val_string(&mut out);
    assert_eq!(out.as_str(), "");
    assert!(ps.get_parameter(0).is_none());
}
