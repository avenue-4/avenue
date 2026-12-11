//! The draw context as [`LavaDrawContext`], the fields the lava update reads from it.
use super::*;

/// `f4[4]` is the stored float at index 4. The `ViewUtilities` floats that Update reads
/// come from the context's view utilities.
#[test]
fn reads_the_zoom_and_the_view_utilities_floats() {
    let dc = ::av_scene3d::draw_context::DrawContext::new();
    let mut f4 = dc.view_params.get();
    f4[4] = 3;
    dc.view_params.set(f4);
    *dc.view_utilities.borrow_mut() = Some(Rc::new(Vu) as Rc<dyn av_iface::s3dlib::draw_context::DrawViewUtilities>);
    let c: &dyn LavaDrawContext = &dc;
    assert_eq!(c.zoom(), 3);
    let got: Vec<f32> =
        [0x98, 0xa0, 0xa4, 0xac, 0x3f4, 0x3f8, 0x3fc, 0x400].iter().map(|o| c.view_utilities_f32(*o)).collect();
    assert_eq!(got, [1.0, 3.0, 4.0, 6.0, 14.0, 15.0, 16.0, 17.0]);
}

/// The `ViewUtilities` of the 3D render: the clipped view-frustum box and the visible rectangle.
struct Vu;
impl av_iface::Object for Vu {}
impl FakeViewUtilitiesInterface for Vu {
    fn view_frustum_box(&self) -> ([f32; 3], [f32; 3]) {
        ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0])
    }
    fn view_rect(&self) -> GridRect<f32> {
        GridRect { x1: 14.0, y1: 15.0, x2: 16.0, y2: 17.0 }
    }
}
impl av_iface::s3dlib::draw_context::DrawViewUtilities for Vu {
    fn f158(&self) -> f32 {
        unreachable!("+0x158")
    }
    fn f15c(&self) -> f32 {
        unreachable!("+0x15c")
    }
    fn is_point_in_view_frustum(&self, _point: &[f32; 3]) -> bool {
        unreachable!("IsPointInViewFrustum")
    }
    fn view_utilities(&self) -> Option<&dyn ViewUtilitiesInterface> {
        Some(self)
    }
}

#[test]
#[should_panic(expected = "SC4DrawContext +0x28")]
fn view_utilities_read_without_them_panics() {
    let dc = ::av_scene3d::draw_context::DrawContext::new();
    LavaDrawContext::view_utilities_f32(&dc, 0x98);
}
