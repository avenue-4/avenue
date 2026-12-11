//! Zero-wave zoom: the dirty rectangles of a zoom load's visible pass become one full redraw.
//! Model-change processing queues a dirty rectangle per inserted and removed model. Dirty-rectangle processing then redraws and saves the backing store once per rectangle (up to 16, the merge limit of the dirty-rectangle list). This code replaces a batch of them with a full view update (reason 4, the engine's own response to an overflowing dirty area) in live play only.
use super::*;

/// A renderer with `n` far-apart rectangles queued (kind 1: no model; 200 px apart, so the
/// merge score stays below -2501 and each keeps its own entry).
fn render_with_dirty_rects(n: i32) -> Rc<Render3D> {
    let r = Render3D::new();
    for i in 0..n {
        r.add_dirty_rectangle_internal(1, [i * 200, 0, i * 200 + 10, 100], None, 0);
    }
    assert_eq!(r.dirty_rectangle_queue.borrow().len(), n.wrap::<usize>());
    r
}

/// Behaviour: in live play a zoom-load batch with more than [`PORT_ZOOM_BATCH_DIRTY_RECTS`]
/// rectangles queued becomes one full view update: the queue is empty (no partial redraw is left
/// for `ProcessDirtyRectangleQueue`) and the backing store is invalid, so the frame redraws the
/// static view and saves the backing store once.
/// Why: B0444; up to 16 partial redraws and 16 backing-store saves per frame while a zoom swapped
/// the screen's models.
#[test]
fn a_zoom_batch_becomes_one_full_redraw() {
    let _ = port_take_zoom_load_batch();
    let r = render_with_dirty_rects(6);
    r.backing_store_valid.set(true);
    port_note_zoom_load_batch();
    assert!(r.port_collapse_zoom_load_dirty_rects(true));
    assert!(r.dirty_rectangle_queue.borrow().is_empty(), "no partial update left");
    assert!(r.full_view_update.get() && !r.backing_store_valid.get(), "one full redraw");
    assert!(!port_take_zoom_load_batch(), "the signal is taken");
}

/// Behaviour: without a batch, with a small batch, or in the deterministic mode (`live` false),
/// the queue is the original's and goes through `ProcessDirtyRectangleQueue` untouched; the
/// signal is taken in every case.
/// Why: the collapse is for the zoom wave only; ordinary construction and traffic keep their
/// partial updates, and the deterministic mode stays the original's.
#[test]
fn other_frames_keep_the_original_dirty_rectangles() {
    let _ = port_take_zoom_load_batch();
    let r = render_with_dirty_rects(6);
    r.backing_store_valid.set(true);
    assert!(!r.port_collapse_zoom_load_dirty_rects(true), "no batch");
    port_note_zoom_load_batch();
    assert!(!r.port_collapse_zoom_load_dirty_rects(false), "deterministic mode");
    assert!(!port_take_zoom_load_batch(), "taken even when unused");
    assert_eq!(r.dirty_rectangle_queue.borrow().len(), 6);
    assert!(!r.full_view_update.get() && r.backing_store_valid.get());
    let small = render_with_dirty_rects(PORT_ZOOM_BATCH_DIRTY_RECTS.trunc::<i32>());
    port_note_zoom_load_batch();
    assert!(!small.port_collapse_zoom_load_dirty_rects(true), "a small batch keeps its partial updates");
    assert_eq!(small.dirty_rectangle_queue.borrow().len(), PORT_ZOOM_BATCH_DIRTY_RECTS);
}

/// Behaviour: in live play, model changes whose box stays off the viewport never trigger a full view update, however many are queued; the 200th change that reaches the viewport does. The deterministic mode (`live` false) keeps the plain rule: the 200th queued item.
/// Why: measured with `AVENUE_FRAME_LOG=1`, the background loader's off-screen cells after a zoom reached 200 queued changes and forced 20 consecutive full redraws (25-67 ms) that changed no pixel. Off-screen dirty rectangles are dropped by the add step anyway.
#[test]
fn off_screen_model_changes_never_force_a_full_redraw_in_live_play() {
    let off = Render3D::new();
    for n in 1..=300 {
        off.port_note_model_change(n, true, false);
    }
    assert!(!off.full_view_update.get(), "300 off-screen changes: no full redraw");
    assert_eq!(off.st.rd(|s| s.port_visible_model_changes), 0);

    let on = Render3D::new();
    for n in 1..=199 {
        on.port_note_model_change(n, true, true);
    }
    assert!(!on.full_view_update.get(), "199 on-screen changes: not yet");
    on.port_note_model_change(200, true, true);
    assert!(on.full_view_update.get(), "the 200th on-screen change: DoFullViewUpdate(4)");
    assert_eq!(on.st.rd(|s| s.port_visible_model_changes), 0, "the full update restarts the count");

    let det = Render3D::new();
    for n in 1..=199 {
        det.port_note_model_change(n, false, false);
    }
    assert!(!det.full_view_update.get());
    det.port_note_model_change(200, false, false);
    assert!(det.full_view_update.get(), "deterministic: the original's 200th queued item");
}

/// Behaviour: a zoom batch counts only the queued model changes that reach the viewport, so a
/// queue of off-screen changes keeps the frame's partial updates; processing or clearing the
/// queue restarts the count.
/// Why: the collapse is for redraws the screen needs; off-screen changes dirty nothing.
#[test]
fn the_zoom_batch_counts_only_visible_model_changes() {
    let _ = port_take_zoom_load_batch();
    let r = render_with_dirty_rects(2);
    for _ in 0..10 {
        r.model_change_queue.borrow_mut().push(ModelChangeQueueItem {
            model: None,
            change: 0,
            old_bounds: empty_bounds(),
        });
    }
    port_note_zoom_load_batch();
    assert!(!r.port_collapse_zoom_load_dirty_rects(true), "10 off-screen changes do not count");
    assert_eq!(r.dirty_rectangle_queue.borrow().len(), 2);
    r.st.borrow_mut().port_visible_model_changes = 3;
    port_note_zoom_load_batch();
    assert!(r.port_collapse_zoom_load_dirty_rects(true), "2 rectangles + 3 visible changes > 4");
    assert_eq!(r.st.rd(|s| s.port_visible_model_changes), 0);
    r.st.borrow_mut().port_visible_model_changes = 7;
    r.process_model_change_queue();
    assert_eq!(r.st.rd(|s| s.port_visible_model_changes), 0, "processed: the count restarts");
    r.st.borrow_mut().port_visible_model_changes = 7;
    r.clear_model_change_queue();
    assert_eq!(r.st.rd(|s| s.port_visible_model_changes), 0, "cleared: the count restarts");
}

/// Behaviour: a projected rectangle is on screen exactly when the dirty-rectangle add would keep it: right > 0, left < width, bottom > 0, top < height.
#[test]
fn the_viewport_test_is_add_dirty_rectangles() {
    assert!(port_rect_in_viewport([0, 0], [1, 1], 100, 50));
    assert!(port_rect_in_viewport([-500, -500], [500, 500], 100, 50), "covers the viewport");
    assert!(!port_rect_in_viewport([-20, 0], [0, 10], 100, 50), "left of it");
    assert!(!port_rect_in_viewport([100, 0], [120, 10], 100, 50), "right of it");
    assert!(!port_rect_in_viewport([0, -20], [10, 0], 100, 50), "above it");
    assert!(!port_rect_in_viewport([0, 50], [10, 60], 100, 50), "below it");
}

/// Behaviour: shutting a renderer down frees it: the draw context and the view utilities, which
/// the init wired back to the renderer, no longer keep it alive, and the per-thread render flags
/// are cleared.
/// Why: the renderer owns both and each pointed back at it, so every city exit leaked the whole
/// 3D renderer, terrain and lighting.
#[test]
fn shutdown_frees_the_renderer_and_clears_flags() {
    let r = Render3D::new();
    let me: Rc<dyn Render3DInterface> = r.clone();
    r.vu_concrete().borrow_mut().render = Some(me.clone());
    let dc = r.draw_context_s3d();
    *dc.renderer.borrow_mut() = Some(me);
    r.st.borrow_mut().initialized = true;
    port_note_zoom_load_batch();
    port_note_pan_frame();
    let weak_renderer = Rc::downgrade(&r);
    let weak_dc = Rc::downgrade(&dc);
    assert!(r.shutdown_impl());
    drop(dc);
    drop(r);
    assert!(weak_renderer.upgrade().is_none(), "the renderer leaked");
    assert!(weak_dc.upgrade().is_none(), "the draw context leaked");
    assert!(!port_take_zoom_load_batch() && !port_take_pan_frame(), "flags carried over");
}
