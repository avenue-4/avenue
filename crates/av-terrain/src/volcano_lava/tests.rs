use super::*;

/// Per cell, `v2[-1].f2..fa` and `v2->f0`.
#[test]
fn volcano_lava_init_triangle_indices() {
    VolcanoLava::init_triangle_indices(3);
    let v = STATICS.with(|s| s.borrow().s_triangle_indices[..18].to_vec());
    assert_eq!(v, [0, 4, 5, 0, 5, 1, 1, 5, 6, 1, 6, 2, 2, 6, 7, 2, 7, 3]);
}

/// Rounds with `12582912.0f` (the 1.5 × 2^23 magic-number trick) in `ComputeVisibleRect`: floors the minimums and ceils the maximums.
#[test]
fn volcano_lava_sse_floor_ceil() {
    for x in [-3.5f32, -1.0, -0.25, 0.0, 0.5, 1.0, 2.5, 3.0, 3.7, 1000.25] {
        assert_eq!(sse_floor(x), x.floor().trunc_sat::<i32>(), "floor {x}");
        assert_eq!(sse_ceil(x), x.ceil().trunc_sat::<i32>(), "ceil {x}");
    }
}

mod r_o1_08b {
    use super::super::*;

    use std::cell::RefCell;

    thread_local! {
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// In `StartLavaFlow`, when `tick` is set and the flag is 0, the ATM system service is looked up. If the service is unavailable (null), nothing is registered as a tickable object and the flag stays 0.
    #[test]
    fn volcano_lava_start_lava_flow_tick_without_atm() {
        let lava = VolcanoLava::new();
        let t = Terrain::new();
        *lava.terrain.borrow_mut() = Some(Rc::new(t));
        lava.st.borrow_mut().cell_width = 16.0;
        assert!(
            ::av_api::services::ctx()
                .service::<dyn AnimationTickManagerInterface>(::av_api::SERVICE_ANIMATION_TICK_MANAGER)
                .is_none(),
            "no SL::ATM() in this test"
        );
        lava.start_lava_flow(0.0, 0.0, 16.0, true);
        assert_eq!(lava.st.borrow().tickable_added, 0);
    }

    fn lava_with_terrain(cells: i32) -> Rc<VolcanoLava> {
        let lava = VolcanoLava::new();
        let t = Terrain::new();
        t.cell_count_x.set(cells);
        t.cell_count_z.set(cells);
        *lava.terrain.borrow_mut() = Some(Rc::new(t));
        {
            let mut st = lava.st.borrow_mut();
            st.cell_count_x = cells;
            st.cell_count_z = cells;
            st.cell_width = 16.0;
        }
        lava
    }

    struct NoDriver;
    impl Object for NoDriver {
        // AddRef / Release / RefCount kept as written: they do more than count (a forward
        // to a base, a last-release action, a fake that logs the call)
        fn count_op(&self, op: framework::refcount::Op) -> u32 {
            match op {
                framework::refcount::Op::AddRef | framework::refcount::Op::Release | framework::refcount::Op::Get => {
                    unreachable!()
                }
            }
        }
    }

    struct Ctx {
        vu: [(usize, f32); 8],
        log: RefCell<Vec<String>>,
    }
    impl LavaDrawContext for Ctx {
        fn zoom(&self) -> i32 {
            self.log.borrow_mut().push("zoom".into());
            2
        }
        fn view_utilities_f32(&self, off: usize) -> f32 {
            self.log.borrow_mut().push(format!("vu+{off:#x}"));
            self.vu.iter().find(|(o, _)| *o == off).unwrap().1
        }
        fn set_texture(&self, tex: u32, stage: u32) {
            self.log.borrow_mut().push(format!("tex {tex} {stage}"));
        }
        fn set_self_lit_shade(&self, c: &Vector3) {
            self.log.borrow_mut().push(format!("shade {} {} {}", c.x, c.y, c.z));
        }
        fn reset_shade(&self) {
            self.log.borrow_mut().push("reset_shade".into());
        }
        fn set_vertex_buffer(&self, _f: u32, _n: u32, _v: &[LavaVertex]) {
            unreachable!()
        }
        fn draw_prims_indexed(&self, _p: u32, _n: i32, _i: &[u16]) {
            unreachable!()
        }
        fn draw_prims(&self, _p: u32, _f: u32, _n: u32, _v: &[SideVertex]) {
            unreachable!()
        }
        fn set_render_state(&self, st: &PackedRenderState) {
            self.log.borrow_mut().push(format!("rs {:#x} {:#x}", st.state, st.mask));
        }
        fn reset_model_view_transform(&self) {
            self.log.borrow_mut().push("reset_mv".into());
        }
        fn gdriver(&self) -> Rc<dyn Object> {
            self.log.borrow_mut().push("gdriver".into());
            Rc::new(NoDriver)
        }
    }

    /// If the first rectangle is empty (x1 > x2 or y1 > y2), returns true without touching the context.
    /// Otherwise, `ComputeVisibleRect` fills the visible rectangle, and the clipped rectangle becomes the intersection of the first rectangle and the visible rectangle. That is intersected again with the box from `ComputeBoundRectBasedOnTerrainVisibility`, then the
    /// packed render state is set and the model-view transform reset.
    /// The vertex buffer extension is looked up (null when `spRenderProperties` is absent). The lava surface is drawn, then the sides. A rectangle far from the edge draws no sides. Nothing is released, and the function always returns true.
    #[test]
    fn volcano_lava_update() {
        let ctx = Ctx {
            vu: [
                (0x98, 0.0),
                (0xa0, 0.0),
                (0xa4, 1024.0),
                (0xac, 1024.0),
                (0x3f4, 168.0),
                (0x3f8, 160.0),
                (0x3fc, 300.0),
                (0x400, 320.0),
            ],
            log: RefCell::new(Vec::new()),
        };
        let lava = lava_with_terrain(64);
        {
            let mut st = lava.st.borrow_mut();
            st.vert_count_x = 65;
            st.vert_count_z = 65;
            st.surface = vec![LavaVertex::default(); 65 * 65];
        }
        for r in [GridRect { x1: 5, y1: 0, x2: 4, y2: 9 }, GridRect { x1: 0, y1: 5, x2: 9, y2: 4 }] {
            lava.st.borrow_mut().extent_rect = r;
            assert!(lava.update_with(&ctx));
            assert!(ctx.log.borrow().is_empty());
        }

        STATICS.with(|s| {
            let mut s = s.borrow_mut();
            s.sb_render_state_object_inited = true;
            s.s_packed_render_state = PackedRenderState { state: 0x1234, mask: 0x5678 };
        });
        lava.st.borrow_mut().texture_zoom = 2;
        lava.st.borrow_mut().extent_rect = GridRect { x1: 10, y1: 10, x2: 40, y2: 20 };
        assert!(lava.update_with(&ctx));
        // visível: floor(0) = 0, floor(0) = 0, min(ceil(64), 64), min(ceil(64), 64).
        assert_eq!(lava.st.borrow().visible_rect, GridRect { x1: 0, y1: 0, x2: 64, y2: 64 });
        // caixa: floor(10.5) - 12 = -2, 10 - 12 = -2, ceil(18.75) + 12 = 31, 20 + 12 = 32.
        assert_eq!(lava.st.borrow().draw_rect, GridRect { x1: 10, y1: 10, x2: 31, y2: 20 });
        assert_eq!(
            *ctx.log.borrow(),
            [
                "vu+0x98",
                "vu+0xa0",
                "vu+0xa4",
                "vu+0xac",
                "vu+0x3f4",
                "vu+0x3f8",
                "vu+0x3fc",
                "vu+0x400",
                "rs 0x1234 0x5678",
                "reset_mv",
                "gdriver",
                "zoom",
                "shade 1 1 1",
                "reset_shade"
            ]
        );

        // The first rectangle is outside the visible area: IntersectRect zeroes the clipped rectangle
        // ({0,0,0,0} is not empty) and the drawing goes on; with the clipped rectangle at the edge,
        // DrawSides sets the texture of the sides (without binding: nothing) and draws the sides of
        // x = 0 / z = 0 (alpha 0: no DrawPrims).
        ctx.log.borrow_mut().clear();
        lava.st.borrow_mut().extent_rect = GridRect { x1: 100, y1: 100, x2: 120, y2: 120 };
        assert!(lava.update_with(&ctx));
        assert_eq!(lava.st.borrow().draw_rect, GridRect { x1: 0, y1: 0, x2: 0, y2: 0 });
        assert_eq!(ctx.log.borrow().len(), 14);
    }
}

/// A surface texture binding with a fixed frame count, standing in for the loaded lava texture.
struct FixedFrames(u32);
impl LavaTexBinding for FixedFrames {
    fn texture(&self, frame: usize) -> u32 {
        frame.trunc::<u32>()
    }
    fn count(&self) -> u32 {
        self.0
    }
}

/// With a surface texture bound for the current zoom, each animation tick adds `dt` to the frame
/// timer. Once the timer passes the animation-frame duration it resets to 0 and the frame advances,
/// wrapping to 0 after the binding's last frame. The state is read and then written inside the same
/// tick, so no borrow of it may outlive the binding lookup.
#[test]
fn volcano_lava_do_animation_tick_advances_bound_texture_frame() {
    let zoom: usize = 3;
    STATICS.with(|s| s.borrow_mut().surface_tex_binding[zoom] = Some(Rc::new(FixedFrames(2))));
    let lava = VolcanoLava::new();
    {
        let mut st = lava.st.borrow_mut();
        st.texture_zoom = zoom.trunc::<i32>();
        // No production: the tick stays on the texture animation and never reaches the burn step,
        // which needs the flammability simulator.
        st.lava_production_rate = 0.0;
    }
    let duration = tuning().k_animation_frame_duration;

    lava.do_animation_tick(duration);
    assert_eq!((lava.st.borrow().frame_time, lava.st.borrow().frame), (duration, 0));

    lava.do_animation_tick(1);
    assert_eq!((lava.st.borrow().frame_time, lava.st.borrow().frame), (0, 1));

    lava.do_animation_tick(duration + 1);
    assert_eq!((lava.st.borrow().frame_time, lava.st.borrow().frame), (0, 0));

    STATICS.with(|s| s.borrow_mut().surface_tex_binding[zoom] = None);
}
