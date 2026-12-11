//! Exercises `Update` and `DrawPath` with a logging `DrawContext` double; the expected strips are computed by hand from the formulas.
use super::*;

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    strips: Vec<(u32, u32, u32, Vec<PathVertex>)>,
}
impl PathDrawContext for Log {
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[PathVertex]) {
        self.calls.push(format!("D {prim} {format} {count}"));
        self.strips.push((prim, format, count, verts.to_vec()));
    }
    fn depth_offset(&self) -> i32 {
        9
    }
    fn set_depth_offset(&mut self, offset: i32) {
        self.calls.push(format!("DO {offset}"));
    }
    fn reset_model_view_transform(&mut self) {
        self.calls.push("RMV".into());
    }
    fn set_model_transform(&mut self, t: &Transform) {
        let r = &t.rot.rows;
        self.calls
            .push(format!("MT {} {} {} {} {} {:?}", t.generation, t.flags, r[0].x, r[1].y, r[2].z, t.trans_scale));
    }
    fn set_render_state(&mut self, state: &PackedRenderStateBits) {
        self.calls.push(format!("RS {:x}", state.state));
    }
    fn set_texture(&mut self, texture: i32, stage: i32) {
        self.calls.push(format!("T {texture} {stage}"));
    }
    fn set_tex_wrap_modes(&mut self, s: i32, t: i32, stage: i32) {
        self.calls.push(format!("W {s} {t} {stage}"));
    }
}

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}
fn vert(x: f32, y: f32, z: f32, color: u32, u: f32, vv: f32) -> PathVertex {
    PathVertex { x, y, z, color, u, v: vv }
}
fn view(thickness: f32) -> PathView {
    let mut p = PathView::new();
    p.set_thickness(thickness);
    p.render_state[0].state = 0x40;
    p.render_state[1].state = 0x48;
    p
}
fn path(color: u32, flags: u32, scale: f32, pts: &[Vector3]) -> PathInfo {
    PathInfo { color, flags, texture_scale: scale, vertices: pts.iter().copied().collect(), ..Default::default() }
}

#[test]
fn draw_path_needs_two_vertices() {
    let p = view(1.0);
    let mut log = Log::default();
    p.draw_path(&mut log, &path(0x11223344, 0, 4.0, &[v(1.0, 2.0, 3.0)]));
    p.draw_path(&mut log, &path(0x11223344, 0, 4.0, &[]));
    assert!(log.calls.is_empty());
}

#[test]
fn draw_path_straight_segment() {
    let p = view(1.0);
    let mut log = Log::default();
    let color = 0x11223344u32;
    p.draw_path(&mut log, &path(color, 0, 4.0, &[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)]));
    assert_eq!(log.calls, ["RS 40", "D 1 10 4"]);
    let c = color.rotate_left(8).swap_bytes();
    assert_eq!(
        log.strips[0].3,
        [
            vert(0.0, 0.0, -1.0, c, 0.0, 0.0),
            vert(0.0, 0.0, 1.0, c, 0.0, 1.0),
            vert(10.0, 0.0, -1.0, c, 20.0, 0.0),
            vert(10.0, 0.0, 1.0, c, 20.0, 1.0),
        ]
    );
}

#[test]
fn draw_path_miter_joint_and_texture_coordinates() {
    let p = view(1.0);
    let mut log = Log::default();
    let pts = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0), v(10.0, 0.0, 10.0)];
    p.draw_path(&mut log, &path(0, 0, 4.0, &pts));
    let s = &log.strips[0].3;
    assert_eq!(log.strips[0].2, 6);
    assert_eq!(s.len(), 6);
    let (mut m0, mut m1) = (v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0));
    p.calc_miter_joint(&pts[0], &pts[1], &pts[2], &mut m0, &mut m1);
    // The joint at the corner, u from the second segment's direction (0, 0, 2) and base 20.
    assert_eq!(s[2], vert(m0.x, m0.y, m0.z, 0, m0.z * 2.0 + 20.0, 0.0));
    assert_eq!(s[3], vert(m1.x, m1.y, m1.z, 0, m1.z * 2.0 + 20.0, 1.0));
    // The end pair: cur -/+ the perpendicular of cur->prev.
    assert_eq!(s[4], vert(11.0, 0.0, 10.0, 0, 40.0, 0.0));
    assert_eq!(s[5], vert(9.0, 0.0, 10.0, 0, 40.0, 1.0));
}

#[test]
fn draw_path_arrowheads_and_binding() {
    let p = view(1.0);
    let mut log = Log::default();
    let mut info = path(0xff, 3, 4.0, &[v(0.0, 0.0, 0.0), v(20.0, 0.0, 0.0)]);
    let b = av_scene3d::texture_binding::TextureBindingRef::standalone(vec![77, 5]);
    info.binding = Some(Rc::new(b) as Rc<TextureBindingRef>);
    p.draw_path(&mut log, &info);
    assert_eq!(log.calls, ["RS 40", "D 0 10 3", "D 0 10 3", "RS 48", "T 77 0", "W 3 3 0", "D 1 10 4", "RS 40"]);
    // The start arrow moved prev to its base (x = 4.5 * thickness), the end one moved cur back.
    let s = &log.strips[2].3;
    assert_eq!((s[0].x, s[1].x), (4.5, 4.5));
    assert_eq!((s[2].x, s[3].x), (15.5, 15.5));
}

#[test]
fn update_draws_every_path_between_depth_offsets() {
    let mut p = view(1.0);
    let mut log = Log::default();
    p.paths.push(path(0, 0, 1.0, &[v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0)]));
    p.paths.push(path(0, 0, 1.0, &[v(5.0, 0.0, 0.0), v(5.0, 0.0, 1.0)]));
    assert!(p.update(&mut log));
    assert!(log.calls.is_empty(), "nothing before Init");
    p.initialized = true;
    assert!(p.update(&mut log));
    assert_eq!(
        log.calls,
        ["DO 15", "RMV", "MT 0 0 1 1 1 [0.0, 0.0, 0.0, 1.0]", "RS 40", "D 1 10 4", "RS 40", "D 1 10 4", "DO 9"]
    );
}
