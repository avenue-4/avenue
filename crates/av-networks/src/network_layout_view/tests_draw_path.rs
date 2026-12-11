//! Tests the path drawing routine against a logging `DrawContext` double, covering each branch (too-short path, plain strip, miter joints, both arrowheads, texture) and checking vertices computed by hand for axis-aligned paths.
use super::*;
use crate::path_view::PathInfo;

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    strips: Vec<Vec<PathVertex>>,
}
impl LayoutDrawContext for Log {
    fn depth_offset(&self) -> i32 {
        0
    }
    fn set_depth_offset(&mut self, v: i32) {
        self.calls.push(format!("SetDepthOffset {v}"));
    }
    fn reset_model_view_transform(&mut self) {
        self.calls.push("ResetModelViewTransform".into());
    }
    fn set_model_transform(&mut self, _t: &[u32; 14]) {
        self.calls.push("SetModelTransform".into());
    }
    fn reset_transparency(&mut self) {
        unreachable!("DrawPath does not reset the transparency")
    }
    fn set_render_state(&mut self, rs: &PackedRenderStateBits) {
        self.calls.push(format!("SetRenderState {:x}", rs.state));
    }
    fn set_vertex_buffer(&mut self, _format: u32, _count: u32, _verts: &[VertexV3FC4UB]) {
        unreachable!("DrawPath does not use a vertex buffer")
    }
    fn draw_prims(&mut self, _prim: u32, _first: u32, _count: u32) {
        unreachable!("DrawPath draws immediate vertices")
    }
    fn set_texture(&mut self, texture: i32, stage: i32) {
        self.calls.push(format!("SetTexture {texture} {stage}"));
    }
    fn set_tex_wrap_modes(&mut self, s: i32, t: i32, stage: i32) {
        self.calls.push(format!("SetTexWrapModes {s} {t} {stage}"));
    }
    fn draw_path_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[PathVertex]) {
        assert_eq!(verts.len(), count as usize);
        self.calls.push(format!("DrawPrims {prim} {format} {count}"));
        self.strips.push(verts.to_vec());
    }
}

fn view() -> PathView {
    let mut v = PathView::new();
    v.thickness = 2.0;
    v.render_state[0].state = 0xa0;
    v.render_state[1].state = 0xb1;
    v
}

fn path(points: &[(f32, f32, f32)], flags: u32, scale: f32) -> PathInfo {
    PathInfo {
        color: 0x8011_2233,
        flags,
        vertices: points.iter().map(|&(x, y, z)| Vector3 { x, y, z }).collect(),
        texture_scale: scale,
        ..Default::default()
    }
}

fn xyzuv(v: &PathVertex) -> [f32; 5] {
    [v.x, v.y, v.z, v.u, v.v]
}

#[test]
fn short_path_draws_nothing() {
    let v = view();
    let mut log = Log::default();
    draw_path(&v, &mut log, &path(&[(1.0, 0.0, 1.0)], 3, 4.0));
    draw_path(&v, &mut log, &path(&[], 3, 4.0));
    assert!(log.calls.is_empty());
}

#[test]
fn straight_segment_strip() {
    let v = view();
    let mut log = Log::default();
    draw_path(&v, &mut log, &path(&[(0.0, 0.0, 0.0), (10.0, 0.0, 0.0)], 0, 4.0));
    assert_eq!(log.calls, ["SetRenderState a0", "DrawPrims 1 10 4"]);
    let s = &log.strips[0];
    // u scale = 4 / (2 + 2) = 1; the start pair perpendicular in z, the end pair taken backwards.
    assert_eq!(xyzuv(&s[0]), [0.0, 0.0, -2.0, 0.0, 0.0]);
    assert_eq!(xyzuv(&s[1]), [0.0, 0.0, 2.0, 0.0, 1.0]);
    assert_eq!(xyzuv(&s[2]), [10.0, 0.0, -2.0, 10.0, 0.0]);
    assert_eq!(xyzuv(&s[3]), [10.0, 0.0, 2.0, 10.0, 1.0]);
    // Color 0x80112233 -> bswap32(rotl 8) = 0x80332211 (RGBA bytes).
    assert!(s.iter().all(|p| p.color == 0x8033_2211));
}

#[test]
fn miter_joint_and_accumulated_u() {
    let v = view();
    let mut log = Log::default();
    // An L: (0,0,0) -> (10,0,0) -> (10,0,10); scale 8 gives u scale 2.
    draw_path(&v, &mut log, &path(&[(0.0, 0.0, 0.0), (10.0, 0.0, 0.0), (10.0, 0.0, 10.0)], 0, 8.0));
    assert_eq!(log.calls, ["SetRenderState a0", "DrawPrims 1 10 6"]);
    let s = &log.strips[0];
    let mut m0 = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
    let mut m1 = m0;
    v.calc_miter_joint(
        &Vector3 { x: 0.0, y: 0.0, z: 0.0 },
        &Vector3 { x: 10.0, y: 0.0, z: 0.0 },
        &Vector3 { x: 10.0, y: 0.0, z: 10.0 },
        &mut m0,
        &mut m1,
    );
    assert_eq!([s[2].x, s[2].y, s[2].z], [m0.x, m0.y, m0.z]);
    assert_eq!([s[3].x, s[3].y, s[3].z], [m1.x, m1.y, m1.z]);
    // Segment 2 runs along +z: u = 2 * z - 2 * 0 + 20 (the length done, 10 * 2).
    assert_eq!(s[2].u, m0.z * 2.0 + 20.0);
    // The end pair: backwards along -z, so the first vertex is at x + 2.
    assert_eq!(xyzuv(&s[4]), [12.0, 0.0, 10.0, 40.0, 0.0]);
    assert_eq!(xyzuv(&s[5]), [8.0, 0.0, 10.0, 40.0, 1.0]);
}

#[test]
fn arrowheads_and_texture() {
    let v = view();
    let mut log = Log::default();
    let mut p = path(&[(0.0, 0.0, 0.0), (40.0, 0.0, 0.0)], 3, 4.0);
    p.binding = Some(Rc::new(::av_scene3d::texture_binding::TextureBindingRef::standalone(vec![77, 78])));
    draw_path(&v, &mut log, &p);
    assert_eq!(
        log.calls,
        [
            "SetRenderState a0",
            "DrawPrims 0 10 3",
            "DrawPrims 0 10 3",
            "SetRenderState b1",
            "SetTexture 77 0",
            "SetTexWrapModes 3 3 0",
            "DrawPrims 1 10 4",
            "SetRenderState a0",
        ]
    );
    // The arrowheads (length min(40 - 2, 4.5 * 2) = 9) move both ends inwards.
    let s = &log.strips[2];
    assert_eq!([s[0].x, s[1].x], [9.0, 9.0]);
    assert_eq!([s[2].x, s[3].x], [31.0, 31.0]);
    assert_eq!(xyzuv(&s[0]), [9.0, 0.0, -2.0, 0.0, 0.0]);
    assert_eq!(xyzuv(&s[3]), [31.0, 0.0, 2.0, 22.0, 1.0]);
}

#[test]
fn update_draws_each_path_in_order() {
    let obj = PathViewObject::new();
    {
        let mut v = obj.view.borrow_mut();
        *v = view();
        v.paths.push(path(&[(0.0, 0.0, 0.0), (10.0, 0.0, 0.0)], 0, 4.0));
        v.paths.push(path(&[(5.0, 0.0, 0.0)], 0, 4.0));
        v.paths.push(path(&[(0.0, 0.0, 0.0), (0.0, 0.0, 10.0)], 0, 4.0));
    }
    let mut log = Log::default();
    assert!(obj.update_with(&mut log));
    assert_eq!(
        log.calls,
        [
            "SetDepthOffset 15",
            "ResetModelViewTransform",
            "SetModelTransform",
            "SetRenderState a0",
            "DrawPrims 1 10 4",
            "SetRenderState a0",
            "DrawPrims 1 10 4",
            "SetDepthOffset 0",
        ]
    );
}
