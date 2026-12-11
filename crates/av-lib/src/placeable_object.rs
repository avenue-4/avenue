//! Fields: reference count, model count, the first model, the array of the other models (count - 1 entries used), the overlay ids, the overlay manager, the quad records, and a flags word.
//! Flags: bit 0 overlays visible, bit 1 visible in the renderer, bits 2..6 zoom levels created for, bits 7..10 rotations created for.

use av_iface::prelude::ctx;
use framework::cast::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::{
    ModelInstanceInterface, Object, OverlayManagerInterface, PlaceableObject3DInterface, Render3DInterface,
};

type Model = Rc<dyn ModelInstanceInterface>;

/// `SL::spRenderer` as Render3DInterface (the dyn Any slot of the av_iface).
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

fn same_model(a: &Model, b: &Model) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// PlaceableObject3D.
pub struct PlaceableObject3D {
    ref_count: Cell<u16>,
    model_count: Cell<i16>,
    first: RefCell<Option<Model>>,
    /// `None` is the null array.
    extra: RefCell<Option<Vec<Option<Model>>>>,
    overlays: RefCell<Vec<u32>>,
    overlay_manager: RefCell<Option<Rc<dyn OverlayManagerInterface>>>,
    flags: Cell<u32>,
}

impl PlaceableObject3D {
    /// Creates an object with everything zeroed and flags set to 1. Memory is managed by Rc here, so no custom allocator is needed.
    pub fn new() -> Rc<Self> {
        Rc::new(PlaceableObject3D {
            ref_count: Cell::new(0),
            model_count: Cell::new(0),
            first: RefCell::new(None),
            extra: RefCell::new(None),
            overlays: RefCell::new(Vec::new()),
            overlay_manager: RefCell::new(None),
            flags: Cell::new(1),
        })
    }

    /// The flags dword.
    pub fn flags(&self) -> u32 {
        self.flags.get()
    }

    /// Sets the flags dword (tests; the visibility and overlay-visibility setters belong to another
    /// sheet).
    pub fn set_flags(&self, f: u32) {
        self.flags.set(f);
    }

    /// Test/setup hook: the first model, the extra array and the count as the original stores
    /// them (`AddModel` belongs to another sheet).
    pub fn set_models_raw(&self, first: Option<Model>, extra: Option<Vec<Option<Model>>>, count: i16) {
        *self.first.borrow_mut() = first;
        *self.extra.borrow_mut() = extra;
        self.model_count.set(count);
    }

    /// The overlay ids and manager (tests; `AddOverlay` is another sheet's).
    pub fn set_overlays_raw(&self, ids: Vec<u32>, mgr: Option<Rc<dyn OverlayManagerInterface>>) {
        *self.overlays.borrow_mut() = ids;
        *self.overlay_manager.borrow_mut() = mgr;
    }

    /// The length of the extra array (`None` when null).
    pub fn extra_len(&self) -> Option<usize> {
        self.extra.borrow().as_ref().map(std::vec::Vec::len)
    }

    /// Replaces the extra-model array with a fresh one of `n` slots, initially `None`. With two or more models, the existing count - 1 entries are copied across and the old array is dropped.
    pub fn resize_model_instance_array(&self, n: i32) {
        let mut v: Vec<Option<Model>> = vec![None; n.max(0).wrap::<usize>()];
        let count = self.model_count.get();
        let old = self.extra.borrow_mut().take();
        if count >= 2 {
            let old = old.expect("model array null with two models (the original crashes)");
            let kept = count.wrap::<usize>() - 1;
            v[..kept].clone_from_slice(&old[..kept]);
        }
        *self.extra.borrow_mut() = Some(v);
    }

    /// Enables or disables every overlay id according to whether the object is visible and the overlays-visible flag is set.
    pub fn do_overlay_visibility_change(&self) {
        let on = if self.is_visible() { self.flags.get() & 1 != 0 } else { false };
        let ids = self.overlays.borrow().clone();
        if ids.is_empty() {
            return;
        }
        let mgr = self.overlay_manager.borrow().clone().expect("overlay manager null (the original crashes)");
        for id in ids {
            mgr.set_overlay_enabled(id, on);
        }
    }

    /// Adds all models to the renderer. With no models this returns true. Otherwise every model is inserted (none are skipped) and the result is the AND of the individual results.
    pub fn add_models_to_renderer(&self) -> bool {
        let count = self.model_count.get();
        if count.cast_unsigned() == 0 {
            return true;
        }
        let r = sl_renderer().expect("SL::spRenderer null (the original crashes)");
        let mut acc = r.insert_model(self.first.borrow().as_ref());
        if count >= 2 {
            let extra = self.extra.borrow().clone().expect("model array null (the original crashes)");
            for m in extra.iter().take(count.wrap::<usize>() - 1) {
                let ok = r.insert_model(m.as_ref());
                acc = ok && acc;
            }
        }
        acc
    }

    /// Removes every model from the renderer.
    pub fn remove_models_from_renderer(&self) {
        let count = self.model_count.get();
        if count.cast_unsigned() == 0 {
            return;
        }
        let r = sl_renderer().expect("SL::spRenderer null (the original crashes)");
        r.remove_model(self.first.borrow().as_ref());
        if count >= 2 {
            let extra = self.extra.borrow().clone().expect("model array null (the original crashes)");
            for m in extra.iter().take(count.wrap::<usize>() - 1) {
                r.remove_model(m.as_ref());
            }
        }
    }

    /// Releases every model, sets the count to 0, then drops the object (the Rc drop).
    pub fn final_release(&self) {
        let count = self.model_count.get();
        drop(self.first.borrow_mut().take());
        if count >= 2
            && let Some(extra) = self.extra.borrow_mut().as_mut()
        {
            for m in extra.iter_mut().take(count.wrap::<usize>() - 1) {
                drop(m.take().expect("null model (the original crashes)"));
            }
        }
        self.model_count.set(0);
    }
}

/// Drop: calls `RemoveAll`, then frees the quad vector, releases the overlay manager and frees the overlay id vector by dropping those fields.
impl Drop for PlaceableObject3D {
    fn drop(&mut self) {
        PlaceableObject3DInterface::remove_all(self);
    }
}

impl Object for PlaceableObject3D {
    // The interface lookup: IIDs 0xc6bb5efa and 1 return this (AddRef); see `query_rc`.
    framework::interfaces! { PlaceableObject3D {
        dyn PlaceableObject3DInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the u16 reference count (sign-extended).
            framework::refcount::Op::AddRef => {
                let v = self.ref_count.get().wrapping_add(1);
                self.ref_count.set(v);
                i32::from(v.cast_signed()).cast_unsigned()
            }
            // Decrements the u16 reference count (sign-extended) while it stays above one. Otherwise `FinalRelease` runs (the last Rc drop frees the object) and 0 is returned.
            framework::refcount::Op::Release => {
                let c = i32::from(self.ref_count.get().cast_signed());
                if c >= 2 {
                    let v = (c - 1).trunc::<i16>();
                    self.ref_count.set(v.cast_unsigned());
                    return i32::from(v).cast_unsigned();
                }
                self.final_release();
                0
            }
            framework::refcount::Op::Get => u32::from(self.ref_count.get()),
        }
    }
}

impl PlaceableObject3DInterface for PlaceableObject3D {
    /// Returns the model count, sign-extended.
    fn get_model_count(&self) -> i32 {
        i32::from(self.model_count.get())
    }

    /// Copies out up to `n` models, with `n` capped at the model count: the first model, then the extra array.
    fn get_models(&self, out: &mut [Option<Model>], n: &mut u32) -> u32 {
        let count = i32::from(self.model_count.get()).cast_unsigned();
        let v = (*n).min(count);
        *n = v;
        if v == 0 {
            return 0;
        }
        out[0] = self.first.borrow().clone();
        let extra = self.extra.borrow();
        if v > 1 {
            let extra = extra.as_ref().expect("model array null (the original crashes)");
            out[1..v as usize].clone_from_slice(&extra[..v as usize - 1]);
        }
        v
    }

    /// Adds a model, taking a new reference to it. The first model goes in the first slot. Others go in the extra array, which is resized to count first, and the new model is placed in slot count - 1. The count grows. When visible, the model is also inserted into the renderer (result ignored). Returns true. A null model panics.
    fn add_model(&self, m: Option<&Model>) -> bool {
        let m = m.expect("null model (AddRef on null in the original)").clone();
        let count = self.model_count.get().cast_unsigned();
        if count == 0 {
            *self.first.borrow_mut() = Some(m.clone());
        } else {
            self.resize_model_instance_array(i32::from(count.cast_signed()));
            let i = (i32::from(count.cast_signed()) - 1).wrap::<usize>();
            self.extra.borrow_mut().as_mut().expect("array just resized")[i] = Some(m.clone());
        }
        self.model_count.set(count.wrapping_add(1).cast_signed());
        if self.flags.get() & 2 != 0 {
            sl_renderer().expect("SL::spRenderer null (the original crashes)").insert_model(Some(&m));
        }
        true
    }

    /// Removes a model. When visible, it is first taken out of the renderer. The first model is replaced by the last extra model, and the array is freed when two models remained. An extra model is removed by closing the gap and nulling the last slot, and the array is freed when it was the only one. The model is released and the count drops. Returns false if the model is absent.
    fn remove_model(&self, m: Option<&Model>) -> bool {
        if self.flags.get() & 2 != 0 {
            sl_renderer().expect("SL::spRenderer null (the original crashes)").remove_model(m);
        }
        let count = self.model_count.get();
        let is_first = match (&*self.first.borrow(), m) {
            (Some(a), Some(b)) => same_model(a, b),
            (None, None) => true,
            _ => false,
        };
        if is_first {
            let mut new_count = i32::from(count);
            let old;
            if count >= 2 {
                let mut extra = self.extra.borrow_mut();
                let arr = extra.as_mut().expect("model array null (the original crashes)");
                let last = arr[count.wrap::<usize>() - 2].take();
                old = self.first.replace(last);
                new_count = i32::from(count.cast_unsigned());
                if new_count == 2 {
                    *extra = None;
                }
            } else {
                old = self.first.replace(None);
            }
            drop(old);
            self.model_count.set((new_count - 1).trunc::<i16>());
            return true;
        }
        let mut extra = self.extra.borrow_mut();
        let Some(arr) = extra.as_mut() else { return false };
        if count < 2 {
            return false;
        }
        let n = count.wrap::<usize>() - 1;
        for i in 0..n {
            let hit = match (&arr[i], m) {
                (Some(a), Some(b)) => same_model(a, b),
                (None, None) => true,
                _ => false,
            };
            if hit {
                let old = arr[i].take();
                for j in i..n - 1 {
                    arr[j] = arr[j + 1].clone();
                }
                arr[n - 1] = None;
                if n - 1 == 0 {
                    *extra = None;
                }
                drop(old);
                self.model_count.set((count.cast_unsigned()).wrapping_sub(1).cast_signed());
                return true;
            }
        }
        false
    }

    /// Adds an overlay id, then enables it when the object is visible and the overlays-visible flag is set. If there is no overlay manager yet, it is taken from the terrain view (manager 0) and stored, with a new reference taken and the old one released. Returns true.
    fn add_overlay(&self, id: u32) -> bool {
        self.overlays.borrow_mut().push(id);
        if self.overlay_manager.borrow().is_none() {
            // Inside a neighbouring tile's placement scene the tile's own overlay manager takes the overlay.
            let m = if crate::placement_scene::active() {
                crate::placement_scene::overlay_manager(0)
            } else {
                let view = crate::sl_accessor::terrain_view().expect("SL::TerrainView() null (the original crashes)");
                view.get_overlay_manager(av_iface::TerrainViewOverlayManagerType(0))
            };
            *self.overlay_manager.borrow_mut() = m;
        }
        let mgr = self.overlay_manager.borrow().clone().expect("overlay manager null (the original crashes)");
        // A neighbouring tile's occupants are never shown through the renderer, yet their overlays are drawn with
        // the tile's terrain, so they are on.
        let on = if crate::placement_scene::active() {
            true
        } else if self.flags.get() & 1 == 0 {
            false
        } else {
            self.is_visible()
        };
        mgr.set_overlay_enabled(id, on);
        true
    }

    /// Sets the visible flag, then updates overlays and renderer membership to match: models are added to the renderer when visible and removed when not.
    fn set_visibility(&self, v: bool) {
        if v == self.is_visible() {
            return;
        }
        self.flags.set((self.flags.get() & 0xffff_fffd).wrapping_add(u32::from(v) * 2));
        self.do_overlay_visibility_change();
        if !v {
            self.remove_models_from_renderer();
            return;
        }
        self.add_models_to_renderer();
    }

    /// Sets the overlays-visible flag. When the object is visible, the overlay enabled state is updated.
    fn set_overlays_visible(&self, v: bool) {
        if (self.flags.get() & 1 != 0) == v {
            return;
        }
        self.flags.set(self.flags.get() & 0xffff_fffe | u32::from(v));
        if !self.is_visible() {
            return;
        }
        self.do_overlay_visibility_change();
    }

    /// Returns the visible flag (bit 1 of the flags word).
    fn is_visible(&self) -> bool {
        (self.flags.get() & 2) >> 1 != 0
    }

    /// Removes everything. Models are taken out of the renderer when visible, each is detached from its owner and released, and the extra array is freed with the count set to 0. Every overlay id is removed from the overlay manager and the id list is cleared. Zoom levels and rotations are reset to 0.
    // The bound is the stored model count, not the array length.
    fn remove_all(&self) {
        if self.flags.get() & 2 != 0 {
            self.remove_models_from_renderer();
        }
        let count = self.model_count.get();
        if count.cast_unsigned() != 0 {
            let first = self.first.borrow_mut().take().expect("null model (the original crashes)");
            first.set_owner(None);
            drop(first);
            if count >= 2 {
                let mut extra = self.extra.borrow_mut();
                let arr = extra.as_mut().expect("model array null (the original crashes)");
                for slot in &mut arr[..(count.wrap::<usize>() - 1)] {
                    let m = slot.clone().expect("null model (the original crashes)");
                    m.set_owner(None);
                    *slot = None;
                    drop(m);
                }
            }
            *self.extra.borrow_mut() = None;
            self.model_count.set(0);
        }
        let ids = self.overlays.borrow().clone();
        if !ids.is_empty() {
            let mgr = self.overlay_manager.borrow().clone().expect("overlay manager null (the original crashes)");
            for id in ids {
                mgr.remove_overlay(id);
            }
            self.overlays.borrow_mut().clear();
        }
        self.set_zoom_levels_created_for(0);
        self.set_rotations_created_for(0);
    }

    /// Returns the zoom levels created for, stored in bits 2..6.
    fn get_zoom_levels_created_for(&self) -> i32 {
        (self.flags.get() >> 2 & 0x1f).cast_signed()
    }

    /// Sets the zoom levels created for, stored in bits 2..6.
    fn set_zoom_levels_created_for(&self, a: u32) {
        self.flags.set(self.flags.get() & 0xffff_ff83 | a << 2);
    }

    /// Returns the rotations created for, stored in bits 7..10.
    fn get_rotations_created_for(&self) -> i32 {
        (self.flags.get() >> 7 & 0xf).cast_signed()
    }

    /// Sets the rotations created for, stored in bits 7..10.
    fn set_rotations_created_for(&self, a: u32) {
        self.flags.set(self.flags.get() & 0xffff_f87f | a << 7);
    }
}
