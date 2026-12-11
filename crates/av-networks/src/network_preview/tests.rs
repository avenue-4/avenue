use super::*;
use std::cell::RefCell;

/// Records the `PreviewDrawContext` calls as names.
struct RecCtx {
    depth: i32,
    log: Vec<String>,
}
impl PreviewDrawContext for RecCtx {
    fn depth_offset(&self) -> i32 {
        self.depth
    }
    fn set_depth_offset(&mut self, v: i32) {
        self.depth = v;
        self.log.push(format!("depth {v}"));
    }
    fn reset_model_view_transform(&mut self) {
        self.log.push("reset_mv".into());
    }
    fn set_model_transform(&mut self, t: &[u32; 14]) {
        self.log.push(format!("model {:#x} {:#x}", t[0], t[1]));
    }
    fn reset_transparency(&mut self) {
        self.log.push("reset_alpha".into());
    }
    fn set_transparency(&mut self, a: f32) {
        self.log.push(format!("alpha {a}"));
    }
    fn set_render_state(&mut self, _rs: &PackedRenderStateBits) {
        self.log.push("render_state".into());
    }
    fn set_vertex_buffer(&mut self, _f: u32, _c: u32, _v: &[PreviewVertex; 4]) {
        self.log.push("vb".into());
    }
    fn draw_prims_indexed(&mut self, _p: u32, _c: i32, _i: &[u16; 6]) {
        self.log.push("draw".into());
    }
    fn set_tex_wrap_modes(&mut self, _s: u32, _t: u32, _st: i32) {
        self.log.push("wrap".into());
    }
    fn set_tex_combiner(&mut self, _c: &[u8; 12], _st: i32) {
        self.log.push("combiner".into());
    }
    fn set_texture(&mut self, _t: u32, _st: i32) {
        self.log.push("texture".into());
    }
}

/// `Update` is the callback the renderer's layer-5 view object list invokes (registered by the network tool's init). It sets depth offset 4, resets the model-view matrix, applies an identity transform, calls `DrawCells` (two passes: alpha reset, then 0.2), restores the caller's depth offset, and returns true. Without cells, only the state calls remain.
#[test]
fn preview_update_sequence() {
    let p = NetworkPreview::new();
    let mut c = RecCtx { depth: 7, log: Vec::new() };
    assert!(p.update(&mut c));
    assert_eq!(c.depth, 7, "the old +0x114 is restored");
    assert_eq!(&c.log[..3], ["depth 4", "reset_mv", "model 0x0 0x3f800000"]);
    assert_eq!(c.log[3], "reset_alpha");
    assert!(c.log.contains(&"alpha 0.2".to_string()));
    assert_eq!(c.log.iter().filter(|l| *l == "wrap").count(), 2);
    assert_eq!(c.log[c.log.len() - 2..], ["reset_alpha", "depth 7"]);
}

/// The network tool's init adds the preview to the renderer's layer-5 view object list via `AddViewObject(preview, 5, 1000)`, and shutdown removes it with `RemoveViewObject(preview)`. The list is drawn in phase 5, after the dynamic view, and receives the same object for both calls, so the preview handle must be the same `Rc` for every request while a holder keeps it; otherwise the removal would miss the added entry.
#[test]
fn preview_view_object_face_is_one_object_per_preview() {
    let p = Rc::new(RefCell::new(NetworkPreview::new()));
    let a = preview_view_object(&p);
    let b = preview_view_object(&p);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&a), Rc::as_ptr(&b)), "AddViewObject and RemoveViewObject see one object");
    let q = Rc::new(RefCell::new(NetworkPreview::new()));
    let c = preview_view_object(&q);
    assert!(!std::ptr::addr_eq(Rc::as_ptr(&a), Rc::as_ptr(&c)), "another preview has its own face");
}
