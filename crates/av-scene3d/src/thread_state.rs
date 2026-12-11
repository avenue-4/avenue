//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

pub(crate) struct ThreadState {
    // model
    /// `DrawBoundingBox::sBoxRenderState` (+ `sBoxRenderStateSet`): packed on the first call.
    pub(crate) box_render_state: std::cell::Cell<Option<crate::packed_render_state::PackedRenderStateBits>>,
    /// `DrawBoundingBox::sBoxMesh`: the static `MeshBuilder` (built on the first call).
    pub(crate) box_mesh: std::cell::RefCell<Option<crate::mesh_builder::MeshBuilder>>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            box_render_state: std::cell::Cell::new(None),
            box_mesh: std::cell::RefCell::new(None),
        }
    };
}
