//! The texture-binding free pool keeps textures warm across zoom changes.
//! Zooming out releases the textures of the closer zoom's models, and zooming back asks for the same keys again. Nothing sets `freePoolMax`, so it stays 0, and `FreeBinding` and `AdjustFreePoolSize` destroy every released binding at once. Each zoom back therefore reloads and re-uploads every texture. The game enables a free pool in `TextureBindingFactoryCom::init` (`PORT_FREE_POOL_MAX_BYTES`), so a released keyed binding is found again by `GetBinding(key)`, which checks the key map first.

use std::cell::RefCell;
use std::rc::Rc;

use av_scene3d::texture_binding::{
    PORT_FREE_POOL_MAX_BYTES, TextureBindingFactory, TextureBindingFactoryInterface, TextureBufferInfo, TextureDriver,
    TextureSource,
};
use framework::cast::*;
use persist::dbpf::TGI;

const GROUP: u32 = 0x1abe_787d;
const TEXELS: [u8; 64 * 64 * 4] = [0; 64 * 64 * 4];

fn tgi(instance_id: u32) -> TGI {
    TGI { type_id: 0x7ab5_0e44, group_id: GROUP, instance_id }
}

/// Every key is a 64 x 64, one-level, one-frame texture; the lookups are recorded.
#[derive(Default)]
struct Source(RefCell<Vec<u32>>);

impl TextureSource for Source {
    fn with_texture(&self, key: &TGI, f: &mut dyn FnMut(&TextureBufferInfo<'_>)) {
        self.0.borrow_mut().push(key.instance_id);
        f(&TextureBufferInfo {
            frames: 1,
            levels: 1,
            width: 64,
            height: 64,
            format: 7,
            data_type: 0,
            level_data: vec![&TEXELS[..]],
        });
    }
}

/// Records `CreateTexture`, `LoadTextureLevel` (uploads) and `DeleteTextures`.
#[derive(Default)]
struct Driver {
    created: RefCell<u32>,
    uploaded: RefCell<u32>,
    deleted: RefCell<Vec<u32>>,
}

impl TextureDriver for Driver {
    fn get_error(&self) -> u32 {
        0
    }
    fn create_texture(&self, _f: u32, _w: u32, _h: u32, _l: u32, _hints: u32) -> u32 {
        let mut c = self.created.borrow_mut();
        *c += 1;
        *c
    }
    fn load_texture_level(
        &self,
        _t: u32,
        _level: u32,
        _x: u32,
        _y: u32,
        _w: u32,
        _h: u32,
        _f: u32,
        _ty: u32,
        _s: u32,
        _d: &[u8],
    ) -> bool {
        *self.uploaded.borrow_mut() += 1;
        true
    }
    fn delete_textures(&self, textures: &[u32]) {
        self.deleted.borrow_mut().extend_from_slice(textures);
    }
}

fn factory() -> (TextureBindingFactory, Rc<Driver>, Rc<Source>) {
    let d = Rc::new(Driver::default());
    let s = Rc::new(Source::default());
    let f = TextureBindingFactory::new();
    assert!(f.init(d.clone(), s.clone()));
    (f, d, s)
}

/// Behaviour: with `freePoolMax` at 0, a released texture is deleted immediately, and the next request for the same key loads and creates it again.
/// Why: this per-zoom reload is what the free pool removes; the bare factory keeps it.
#[test]
fn without_the_port_pool_a_released_texture_is_reloaded() {
    let (f, d, s) = factory();
    assert_eq!(f.free_pool_max(), 0);
    drop(f.get_binding_key(&tgi(1)).unwrap());
    assert_eq!(*d.deleted.borrow(), [1], "destroyed when released");
    drop(f.get_binding_key(&tgi(1)).unwrap());
    assert_eq!(*d.created.borrow(), 2);
    assert_eq!(*s.0.borrow(), [1, 1], "the FSH is read again");
}

/// Behaviour with the game's free pool: zooming away (release) and back (same key) takes the parked binding from the key map, with no FSH read, no new driver texture, and nothing deleted. `GetBinding(key)` checks the key map before the resource manager.
/// Why: zooming back and forth must hit warm textures instead of a visible reload wave.
#[test]
fn the_port_pool_keeps_released_textures_warm_across_zooms() {
    let (f, d, s) = factory();
    f.set_port_free_pool_max(PORT_FREE_POOL_MAX_BYTES);
    let keys: Vec<u32> = (1..=20).collect();
    // Zoom 1: every building texture in use, then the zoom-out releases them all.
    let held: Vec<_> = keys.iter().map(|&k| f.get_binding_key(&tgi(k)).unwrap()).collect();
    let first: Vec<usize> = held.iter().map(av_iface::TextureBindingRef::key).collect();
    drop(held);
    assert!(d.deleted.borrow().is_empty(), "parked, not deleted");
    let (used, _, free, free_bytes) = f.counters();
    assert_eq!((used, free), (0, 20));
    assert!(free_bytes <= PORT_FREE_POOL_MAX_BYTES);
    // Zoom back in: the same textures come back without a load.
    let again: Vec<_> = keys.iter().map(|&k| f.get_binding_key(&tgi(k)).unwrap()).collect();
    assert_eq!(again.iter().map(av_iface::TextureBindingRef::key).collect::<Vec<_>>(), first);
    assert_eq!(*d.created.borrow(), 20, "no second CreateTexture");
    assert_eq!(s.0.borrow().len(), 20, "no second resource lookup");
    assert_eq!(f.counters().0, 20);
}

/// Behaviour: the pool is bounded. Past `freePoolMax`, the oldest released binding is destroyed first, since `AdjustFreePoolSize` pops the front of the free list.
/// Why: a long session over many zooms must not grow driver textures without limit.
#[test]
fn the_port_pool_trims_the_oldest_released_texture_first() {
    let (f, d, _s) = factory();
    f.set_port_free_pool_max(PORT_FREE_POOL_MAX_BYTES);
    let a = f.get_binding_key(&tgi(1)).unwrap();
    let b = f.get_binding_key(&tgi(2)).unwrap();
    drop(a);
    let one = f.counters().3;
    assert!(one > 0);
    // Room for exactly one parked texture.
    assert_eq!(f.set_port_free_pool_max(one), one);
    drop(b);
    assert_eq!(*d.deleted.borrow(), [1], "the oldest (key 1) goes, key 2 stays parked");
    let (_, _, free, free_bytes) = f.counters();
    assert_eq!((free, free_bytes), (1, one));
    // Lowering the maximum trims at once.
    assert_eq!(f.set_port_free_pool_max(0), 0);
    assert_eq!(*d.deleted.borrow(), [1, 2]);
}

/// One zoom change, occupant by occupant: `RemoveModels` releases the occupant's textures of the old zoom, then `AddModels` requests those of the new zoom (here one texture each, all of the same size).
fn change_zoom(f: &TextureBindingFactory, held: &mut Vec<av_scene3d::texture_binding::TextureBindingRef>, base: u32) {
    for i in 1..=held.len().trunc::<u32>() {
        drop(held.remove(0));
        held.push(f.get_binding_key(&tgi(base + i)).unwrap());
    }
}

/// Behaviour: a miss must not take a parked keyed binding of the same size (`GetFreeBinding` reuses the first free record that matches). The texture an occupant released a moment before is the one its next zoom would take, so without the pool every return trip would decode and upload it again. With the pool, zooming 4 -> 3 -> 4 -> 3 -> 4 loads each texture once: no second FSH read, no second `CreateTexture`, no second upload.
/// Why: zooming back to a level already seen must cost cache hits only.
#[test]
fn a_zoom_round_trip_does_not_recycle_parked_textures() {
    let (f, d, s) = factory();
    f.set_port_free_pool_max(PORT_FREE_POOL_MAX_BYTES);
    // Ten occupants at zoom 4 (keys 1..=10); their zoom-3 textures are keys 101..=110.
    let mut held: Vec<_> = (1..=10).map(|k| f.get_binding_key(&tgi(k)).unwrap()).collect();
    for base in [100, 0, 100, 0] {
        change_zoom(&f, &mut held, base);
    }
    assert_eq!(s.0.borrow().len(), 20, "each FSH read once: {:?}", s.0.borrow());
    assert_eq!(*d.created.borrow(), 20, "one driver texture per key");
    assert_eq!(*d.uploaded.borrow(), 20, "one upload per key");
    assert!(d.deleted.borrow().is_empty());
    let (used, _, free, _) = f.counters();
    assert_eq!((used, free), (10, 10), "the other zoom's ten stay parked");
}

/// Behaviour (original): with `freePoolMax` 0 the same zoom round trip reloads every texture on
/// every change (the free list is empty, so nothing is reused or kept).
/// Why: the port's reuse rule only applies with the port pool; the bare factory is unchanged.
#[test]
fn without_the_port_pool_every_zoom_change_reloads() {
    let (f, d, s) = factory();
    let mut held: Vec<_> = (1..=10).map(|k| f.get_binding_key(&tgi(k)).unwrap()).collect();
    for base in [100, 0, 100, 0] {
        change_zoom(&f, &mut held, base);
    }
    assert_eq!(s.0.borrow().len(), 50);
    assert_eq!(*d.created.borrow(), 50);
    assert_eq!(d.deleted.borrow().len(), 40);
}

/// Behaviour: an unkeyed free binding (a texture from `GetBinding(info)` that the caller released) is still reused for a miss of the same size, as `GetFreeBinding` does.
/// Why: only parked keyed textures are worth keeping; driver textures are still recycled.
#[test]
fn the_port_pool_still_reuses_unkeyed_free_bindings() {
    let (f, d, _s) = factory();
    f.set_port_free_pool_max(PORT_FREE_POOL_MAX_BYTES);
    let info = TextureBufferInfo {
        frames: 1,
        levels: 1,
        width: 64,
        height: 64,
        format: 7,
        data_type: 0,
        level_data: vec![&TEXELS[..]],
    };
    let unkeyed = f.get_binding_info(&info).unwrap();
    let texture = unkeyed.texture(0);
    drop(unkeyed);
    let keyed = f.get_binding_key(&tgi(7)).unwrap();
    assert_eq!(keyed.texture(0), texture, "the unkeyed driver texture is taken");
    assert_eq!(*d.created.borrow(), 1);
}

/// A model whose one mesh uses materials 0 and 1 (textures 7, 8 and 7 again) and not material 2
/// (texture 9), in `group`.
fn textured_model(group: u32) -> av_scene3d::ResModel {
    use av_scene3d::material::Material;
    use av_scene3d::res_model::{FrameEntry, ResMesh};
    let mut m = av_scene3d::ResModel::empty(TGI { type_id: 0x5ad0_e817, group_id: group, instance_id: 1 });
    let mat = |ids: &[u32]| {
        let mut mat = Material { layer_count: u8::try_from(ids.len()).unwrap(), ..Default::default() };
        for (l, &id) in ids.iter().enumerate() {
            mat.layers[l].texture_id = id;
        }
        mat
    };
    *m.materials.borrow_mut() = vec![mat(&[7, 8]), mat(&[7]), mat(&[9])];
    let entry = |material| FrameEntry { vertex: 0, index: 0, prim: 0, material };
    m.meshes = vec![ResMesh { flags: 0, name: Vec::new(), frames: vec![entry(0), entry(1)] }];
    m.anim.num_frames = 2;
    m.anim.num_meshes = 1;
    m
}

/// Behaviour: warming a model's textures (`ResModel::port_prewarm_textures`) loads, decodes and uploads each FSH its first `GetModelFrame` will bind, once (texture 7 is in two materials), and parks it keyed on the free list. The later `GetBinding(key)` takes it from the key map with no FSH read and no upload. A material no mesh frame uses (texture 9) is not warmed, the model's layers stay unbound, and a second pass with the same seen set asks nothing.
/// Why: the zoom commit spent 55% of its frame reading and uploading these textures.
#[test]
fn prewarming_a_model_parks_its_textures_in_the_free_pool_once() {
    let (f, d, s) = factory();
    f.set_port_free_pool_max(PORT_FREE_POOL_MAX_BYTES);
    let m = textured_model(GROUP);
    let mut seen = std::collections::HashSet::new();
    assert_eq!(m.port_prewarm_textures(&f, &mut seen, &mut || true), 2);
    assert_eq!(*s.0.borrow(), [7, 8], "each texture read once, the unused material skipped");
    assert_eq!((*d.created.borrow(), *d.uploaded.borrow()), (2, 2));
    let (used, _, free, _) = f.counters();
    assert_eq!((used, free), (0, 2), "released at once: parked on the free list");
    assert!(f.port_is_resident(&tgi(7)) && f.port_is_resident(&tgi(8)) && !f.port_is_resident(&tgi(9)));
    assert!(m.materials.borrow().iter().all(|mat| mat.layers.iter().all(|l| l.binding.is_none())), "model untouched");
    // Dedup: the same seen set asks the factory nothing.
    assert_eq!(m.port_prewarm_textures(&f, &mut seen, &mut || true), 0);
    assert_eq!(s.0.borrow().len(), 2);
    // The lookups of the model's first `GetModelFrame` (`GetBinding(id)`, group 0x1ABE787D) hit.
    let bound: Vec<_> = [7, 8].iter().map(|&id| f.get_binding_id(id).unwrap()).collect();
    assert_eq!(s.0.borrow().len(), 2, "no FSH read at the commit");
    assert_eq!(*d.uploaded.borrow(), 2, "no upload at the commit");
    assert_eq!(f.counters().0, 2, "both in use");
    drop(bound);
}

/// Behaviour (port, B0444): the warm-up stops when the caller's slice says so (asked before each
/// texture) and the textures left are warmed by a later pass; with the original's `freePoolMax` 0
/// (the deterministic mode) it loads nothing at all.
/// Why: the staging (4 ms) and idle prewarm (1.5 ms) slices must hold; the original never warms.
#[test]
fn texture_prewarm_respects_the_slice_and_the_original_pool() {
    let (f, _d, s) = factory();
    let m = textured_model(GROUP);
    let mut seen = std::collections::HashSet::new();
    assert_eq!(m.port_prewarm_textures(&f, &mut seen, &mut || true), 0, "freePoolMax 0: nothing");
    assert!(s.0.borrow().is_empty() && seen.is_empty());
    f.set_port_free_pool_max(PORT_FREE_POOL_MAX_BYTES);
    let mut budget = 1;
    let mut more = || {
        budget -= 1;
        budget >= 0
    };
    assert_eq!(m.port_prewarm_textures(&f, &mut seen, &mut more), 1, "one texture in the slice");
    assert_eq!(m.port_prewarm_textures(&f, &mut seen, &mut || true), 1, "the rest next pass");
    assert_eq!(*s.0.borrow(), [7, 8]);
}
