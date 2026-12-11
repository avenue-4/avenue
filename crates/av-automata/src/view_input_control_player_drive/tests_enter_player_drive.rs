//! Covers the train junction view's `Init` and its cell vectors, the input-control interface of the player-drive controller, the early exit in `Init`, and entering the player-drive view when there is no automaton.
use super::*;
use av_iface::prelude::ctx;
use av_iface::{FakeRender3DInterface, FakeTextureBindingFactoryInterface, FakeView3DWinInterface, Object};

/// Texture binding factory double that records the instance id of every requested key.
struct Factory {
    keys: Rc<RefCell<Vec<u32>>>,
}
impl Object for Factory {}
impl FakeTextureBindingFactoryInterface for Factory {
    fn get_binding_by_key(&self, key: &PersistResourceKey) -> Option<Rc<TextureBindingRef>> {
        assert_eq!((key.type_id, key.group_id), (0x7ab5_0e44, 0x1abe_787d));
        self.keys.borrow_mut().push(key.instance_id);
        None
    }
}

/// Renderer double counting draw-context requests.
#[derive(Default)]
struct Render {
    draw_contexts: std::cell::Cell<u32>,
}
impl Object for Render {}
impl FakeRender3DInterface for Render {
    fn get_draw_context(&self) -> Option<Rc<DrawContext>> {
        self.draw_contexts.set(self.draw_contexts.get() + 1);
        None
    }
}

/// 3D view double recording the stack operation of every input-control change.
#[derive(Default)]
struct View {
    ops: RefCell<Vec<u32>>,
}
impl Object for View {}
impl FakeView3DWinInterface for View {
    fn set_current_view_input_control(
        &self,
        _view_input_control: Option<&Rc<dyn ViewInputControlInterface>>,
        op: View3DWin_ViewInputControlStackOperation,
    ) -> bool {
        self.ops.borrow_mut().push(op.0);
        true
    }
}

#[test]
fn cell_vectors_are_the_normalized_edge_differences() {
    let v = train_junction_cell_vectors();
    let h = std::f32::consts::FRAC_1_SQRT_2;
    for a in 0..4 {
        assert_eq!(v[a * 4 + a], Vector3 { x: 0.0, y: 0.0, z: 0.0 }, "the diagonal is the zero difference");
    }
    // (0,0,8) -> (8,0,0), (0,0,8) -> (16,0,8), (8,0,0) -> (8,0,16).
    let close =
        |p: Vector3, q: [f32; 3]| (p.x - q[0]).abs() < 1e-6 && (p.y - q[1]).abs() < 1e-6 && (p.z - q[2]).abs() < 1e-6;
    assert!(close(v[1], [h, 0.0, -h]));
    assert!(close(v[2], [1.0, 0.0, 0.0]));
    assert!(close(v[4 + 3], [0.0, 0.0, 1.0]));
    for a in 0..4 {
        for b in 0..4 {
            let (p, q) = (v[a * 4 + b], v[b * 4 + a]);
            assert_eq!((p.x, p.y, p.z), (-q.x, -q.y, -q.z), "[{a}][{b}] = -[{b}][{a}]");
        }
    }
}

#[test]
fn junction_view_init_loads_the_bindings_once() {
    let keys = Rc::new(RefCell::new(Vec::<u32>::new()));
    let f = Rc::new(Factory { keys: keys.clone() });
    ctx().set_texture_binding_factory(Some(f as Rc<dyn TextureBindingFactoryInterface>));
    let r = Rc::new(Render::default());
    ctx().set_renderer(Some(r.clone() as Rc<dyn Render3DInterface>));
    // No spRM: GetAnimatedModelFromResourceKey of the 3D type asks it (null in the original).
    let rm_hits = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let jv = TrainJunctionView::new();
        jv.init()
    }));
    assert!(rm_hits.is_err(), "SL::spRM is dereferenced for the models");
    assert_eq!(*keys.borrow(), (0x6be0_9921..=0x6be0_9926).collect::<Vec<u32>>());
    let mut prs = ::av_scene3d::packed_render_state::PackedRenderStateBits::default();
    prs.pack_render_state(true, true, true, true, true, 1, true, 3, 4, 5, 4, 0.0, 1, -1);
    assert_eq!(train_junction_cell_vectors(), kf_cell_vectors());
    // An initialized view does nothing.
    keys.borrow_mut().clear();
    let jv = TrainJunctionView::new();
    jv.put_initialized(true);
    assert!(jv.init());
    assert!(keys.borrow().is_empty());
    assert_eq!(jv.packed_render_state(), 0);
    // The packed state Init stores (`prs.state` and `prs.mask`).
    let jv = TrainJunctionView::new();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| jv.init()));
    assert_eq!(jv.packed_render_state(), (u64::from(prs.mask) << 32) | u64::from(prs.state));
    assert!(r.draw_contexts.get() > 0);
    ctx().set_renderer(None);
    ctx().set_texture_binding_factory(None);
    set_kf_cell_vectors(K_F_CELL_VECTORS);
}

#[test]
fn the_view_input_control_face() {
    let v = ViewInputControlPlayerDrive::new();
    let c = framework::object::RoleLookup::role::<dyn ViewInputControlInterface>(&v).expect("cISC4ViewInputControl");
    assert_eq!(c.get_id(), PLAYER_DRIVE_ID);
    assert!(c.is_self_scrolling_view(), "slot 11 is the class's");
    assert!(framework::object::RoleLookup::role::<dyn ::framework::message2::MessageTarget2Interface>(&v).is_some());
    assert!(framework::object::role_by_id::<dyn ViewInputControlInterface, _>(&v, 0x1234).is_none());
    assert!(crate::automata::PlayerDriveView::driven_automaton(&*v).is_none());
    // Init of an initialized control: true, nothing else.
    v.base.initialized.set(true);
    assert!(ViewInputControlInterface::init(&*c));
    assert!(v.junction_view.borrow().is_none());
    v.base.initialized.set(false);
}

#[test]
fn enter_player_drive_view_choosing_mode() {
    let view = Rc::new(View::default());
    ctx().set_view3d(Some(view.clone() as Rc<dyn View3DWinInterface>));
    crate::automata::AutomataManager::enter_player_drive_view(None, None);
    let pdv = crate::automata::player_drive_view().expect("spPlayerDriveView");
    assert!(pdv.driven_automaton().is_none());
    assert_eq!(*view.ops.borrow(), [0x2], "one input-control change, with the stack cleared");
    // A second call while it exists: nothing.
    crate::automata::AutomataManager::enter_player_drive_view(None, None);
    assert_eq!(view.ops.borrow().len(), 1, "no second change");
    assert!(Rc::ptr_eq(&pdv, &crate::automata::player_drive_view().unwrap()));
    crate::automata::set_sp_player_drive_view(None);
    ctx().set_view3d(None);
}
