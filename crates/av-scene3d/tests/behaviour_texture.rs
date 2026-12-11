//! Behaviour tests of the shipped FSH textures (type 0x7AB50E44) and of the texture-binding pool that turns them into driver textures, run through the test facade (av_testkit's World over the game's .dat files and its FSH reader); the inventory is tests/BEHAVIOURS.md.
//! The data facts come from each record's FSH header: `SHPI`, size, count, directory id, then the first entry's code byte, width, height, and the mip count in the top nibble of the last word. The test reads the layout that the shape-file opener parses.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use av_scene3d::fsh_texture::FSHTexture;
use av_scene3d::texture_binding::{
    TextureBindingFactory, TextureBindingFactoryInterface, TextureDriver, TextureSource,
};
use av_testkit::api::*;
use av_testkit::original;
use framework::cast::*;
use persist::dbpf::TGI;

const FSH: u32 = 0x7ab5_0e44;
const TEXTURE_GROUP: u32 = 0x1abe_787d;
/// The flatbed truck's body: DXT1, 128 x 128, 7 mipmaps (`SimCity_2.dat`).
const BODY: u32 = 0x1066_0000;
/// The flatbed's headlights: DXT3, 64 x 64, no mipmaps (`SimCity_3.dat`).
const HEADLIGHTS: u32 = 0x09c6_cc22;

fn tgi(instance_id: u32) -> TGI {
    TGI { type_id: FSH, group_id: TEXTURE_GROUP, instance_id }
}

fn world() -> Option<World> {
    if !Dat::Game.installed() {
        return None;
    }
    Some(World::builder().resources(Dat::Game).dat_readers().build())
}

fn texture(w: &World, id: u32) -> FSHTexture {
    let bytes = w.resource(FSH, TEXTURE_GROUP, id).expect("the shipped texture");
    FSHTexture::read(tgi(id), &bytes, false).expect("cS3DFSHTextureFactory::SerialRead")
}

/// Behaviour: the texture-binding factory system service registers once on the message server for the texture reload message, however often it is asked
/// to, and shutdown removes the registration.
/// Why: the original factory's Init adds itself for that message so that a device restore reloads its textures; a port without the registration keeps
/// stale textures.
#[test]
fn the_binding_factory_subscribes_to_the_reload_message_once() {
    use av_scene3d::com::TextureBindingFactoryCom;
    use av_scene3d::texture_binding::MSG_RELOAD_TEXTURES;
    use framework::message2::{MessageServer2, MessageServer2Interface};

    let server = MessageServer2::new() as Rc<dyn MessageServer2Interface>;
    let listeners = || {
        let (types, _, _) = server.census_notifications().expect("census");
        types.iter().find(|(t, _)| *t == MSG_RELOAD_TEXTURES).map_or(0, |(_, l)| l.len())
    };
    let factory = TextureBindingFactoryCom::new();
    assert_eq!(listeners(), 0);
    factory.subscribe_reload(server.clone());
    factory.subscribe_reload(server.clone());
    assert_eq!(listeners(), 1);
    factory.shutdown();
    assert_eq!(listeners(), 0);
}

/// Behaviour: a shipped FSH texture reads into its buffer info: one frame, the size of the first entry, and its mip chain (the mipmaps plus the base
/// level).
/// The texture factory's read fills the buffer info at `buffer_info` from the layout of the first entry, and `create_instance` accepts only type
/// 0x7AB50E44.
/// Why: the binding pool creates the driver texture from exactly these numbers.
#[test]
fn a_shipped_texture_reads_its_size_and_mip_chain() {
    original!("cS3DFSHTextureFactory::SerialRead", "cS3DShapeFile::Open, the first entry's layout");
    let Some(w) = world() else { return };
    let body = texture(&w, BODY);
    let i = body.buf_info();
    assert_eq!((i.frames, i.width, i.height, i.levels), (1, 128, 128, 8));
    assert_eq!(i.level_data.len(), 8);
    let lights = texture(&w, HEADLIGHTS);
    let i = lights.buf_info();
    assert_eq!((i.frames, i.width, i.height, i.levels), (1, 64, 64, 1));
    assert_ne!(body.buf_info().format, i.format, "DXT1 and DXT3");
    // The same record under another type is not a texture of this factory.
    let bytes = w.resource(FSH, TEXTURE_GROUP, BODY).unwrap();
    assert!(FSHTexture::read(TGI { type_id: 0x5ad0_e817, ..tgi(BODY) }, &bytes, false).is_none());
    // The info-only path fails on every record: the info-only open returns 0 on all paths.
    assert!(FSHTexture::read(tgi(BODY), &bytes, true).is_none());
}

/// The game's FSH textures as the pool's resource manager (GetResource(key, ResTexture),
/// `GetBufInfo`).
struct DatTextures(HashMap<u32, Vec<u8>>, RefCell<Vec<u32>>);

impl TextureSource for DatTextures {
    fn with_texture(&self, key: &TGI, f: &mut dyn FnMut(&TextureBufferInfo<'_>)) {
        self.1.borrow_mut().push(key.instance_id);
        if key.group_id != TEXTURE_GROUP {
            return;
        }
        let Some(bytes) = self.0.get(&key.instance_id) else { return };
        if let Some(t) = FSHTexture::read(*key, bytes, false) {
            f(&t.buf_info());
        }
    }
}

/// A `SimGL` driver that records `CreateTexture` (format, width, height, levels) and counts the
/// `LoadTextureLevel` calls.
#[derive(Default)]
struct Driver {
    created: RefCell<Vec<(u32, u32, u32, u32)>>,
    loads: RefCell<u32>,
}

impl TextureDriver for Driver {
    fn get_error(&self) -> u32 {
        0
    }
    fn create_texture(&self, internal_format: u32, width: u32, height: u32, levels: u32, _hints: u32) -> u32 {
        let mut c = self.created.borrow_mut();
        c.push((internal_format, width, height, levels));
        100 + c.len().trunc::<u32>()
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
        *self.loads.borrow_mut() += 1;
        true
    }
    fn delete_textures(&self, _textures: &[u32]) {}
}

/// Behaviour: the first `GetBinding` of a key loads the texture through the resource manager and creates one driver texture of its size and levels; later lookups of the key, by key or by ID, hand out the same binding with no load; a key with no record gives no binding.
/// The key map is checked first, then the resource is fetched, then a free binding is reused or a new one created, and image data is set on it. The unsigned-ID lookup goes through the same group.
/// As recorded: one `res()` and `create()` for the first lookup, none for the repeats; a missing key gives `res()` and no binding.
/// Why: every model frame asks for its textures; only the first ask may cost a texture upload.
#[test]
fn a_texture_binding_is_created_once_per_key() {
    original!("cS3DTextureBindingFactory::GetBinding", "the key map first, then the resource");
    original!("cS3DTextureBindingFactory::CreateNewBinding", "CreateTexture of the buffer's size and levels");
    let Some(w) = world() else { return };
    let map = [BODY, HEADLIGHTS].into_iter().map(|id| (id, w.resource(FSH, TEXTURE_GROUP, id).unwrap())).collect();
    let source = Rc::new(DatTextures(map, RefCell::default()));
    let driver = Rc::new(Driver::default());
    let f = TextureBindingFactory::new();
    assert!(f.init(driver.clone(), source.clone()));
    let a = f.get_binding_key(&tgi(BODY)).expect("the body binding");
    let created = driver.created.borrow().clone();
    assert_eq!(created.len(), 1);
    assert_eq!((created[0].1, created[0].2, created[0].3), (128, 128, 8));
    assert_eq!(*driver.loads.borrow(), 8, "one LoadTextureLevel per level");
    assert_eq!(*source.1.borrow(), [BODY]);
    let b = f.get_binding_key(&tgi(BODY)).expect("again");
    let c = f.get_binding_id(BODY).expect("by ID: group 0x1ABE787D");
    assert_eq!((a.key(), b.key()), (c.key(), c.key()));
    assert_eq!(driver.created.borrow().len(), 1, "no second texture");
    assert_eq!(*source.1.borrow(), [BODY], "no second resource lookup");
    assert!(f.get_binding_key(&TGI { group_id: 0xbadb_57f1, ..tgi(BODY) }).is_none(), "another group is another key");
    let lights = f.get_binding_key(&tgi(HEADLIGHTS)).expect("the headlights binding");
    assert_ne!(lights.key(), a.key());
    let c1 = driver.created.borrow()[1];
    assert_eq!((c1.1, c1.2, c1.3), (64, 64, 1));
    let (used, _, free, _) = f.counters();
    assert_eq!((used, free), (2, 0));
}
