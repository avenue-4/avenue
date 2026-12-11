//! T4.2, T4.3 and T4.4: the placement worlds of the model maker. The open city's path keeps the original's calls; a
//! neighbouring tile's occupants get fresh models handed only to the caller's sink; at night every building of a
//! tile, and every night-lit prop, shows its night texture.
use std::cell::UnsafeCell;

use super::*;
use av_iface::{
    FakeMeshAndMaterialInterface, FakeModelInstanceInterface, FakeOccupantInterface, FakePropOccupantInterface,
    FakeRender3DInterface, FakeResModelInterface, FakeTextureBindingFactoryInterface,
};
use av_testkit::occupants::{FakeOccupant, FakeOccupantManager, FakeValue};

const DAY: u32 = 0x0003_1200;
const NIGHT: u32 = DAY + 0x8000;
const MODEL_TYPE: u32 = 0x5ad0_e817;
const MODEL_GROUP: u32 = 0x1234_5678;
const MODEL_INSTANCE: u32 = 0x0000_4400;

/// A model instance with one material whose first layer is bound to the day texture.
struct Model {
    me: std::rc::Weak<Model>,
    properties: Cell<i32>,
    owner: RefCell<Option<Rc<dyn Object>>>,
    material: UnsafeCell<Material>,
}

impl Model {
    fn new() -> Rc<Model> {
        let mut material = Material::default();
        material.layer_count = 1;
        material.layers[0].texture_id = DAY;
        material.layers[0].binding = Some(TextureBindingRef::standalone(vec![]));
        Rc::new_cyclic(|me| Model {
            me: me.clone(),
            properties: Cell::new(0),
            owner: RefCell::new(None),
            material: UnsafeCell::new(material),
        })
    }

    fn material(&self) -> Material {
        // SAFETY: the tests are single-threaded and hold no other reference to the material while reading it.
        unsafe { (*self.material.get()).clone() }
    }
}

impl Object for Model {}
impl FakeModelInstanceInterface for Model {
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        self.owner.borrow().clone()
    }
    fn set_owner(&self, owner: Option<&Rc<dyn Object>>) {
        *self.owner.borrow_mut() = owner.cloned();
    }
    fn set_transform(&self, _transform: &Transform) {}
    fn get_properties(&self) -> i32 {
        self.properties.get()
    }
    fn set_properties(&self, properties: i32) {
        self.properties.set(properties & 0xffff);
    }
    fn get_draw_attributes(&self) -> [u32; 5] {
        [0; 5]
    }
    fn set_draw_attributes(&self, _attributes: &mut DrawAttributeWords) {}
    fn as_mesh_and_material(&self) -> Option<Rc<dyn MeshAndMaterialInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn MeshAndMaterialInterface>)
    }
}
impl FakeMeshAndMaterialInterface for Model {
    fn mesh_count(&self) -> i32 {
        1
    }
    fn material_mut(&self, value: u32) -> *mut Material {
        if value == 0 { self.material.get() } else { std::ptr::null_mut() }
    }
}

/// A model resource whose instance 0 is a new [`Model`] each time; it keeps every instance it made.
#[derive(Default)]
struct Res {
    made: RefCell<Vec<Rc<Model>>>,
}
impl Object for Res {}
impl FakeResModelInterface for Res {
    fn get_model_bounds(&self, out: &mut BoundingBox) {
        out.min = Vector3 { x: -8.0, y: 0.0, z: -8.0 };
        out.max = Vector3 { x: 8.0, y: 20.0, z: 8.0 };
    }
    fn get_model_instance(&self, _value: u32, out: &mut Option<Rc<dyn ModelInstanceInterface>>) -> bool {
        let m = Model::new();
        self.made.borrow_mut().push(m.clone());
        *out = Some(m);
        true
    }
}

/// A model environment that records the resource keys and the positions it is asked to place models at.
struct Env {
    res: Rc<Res>,
    cache: bool,
    keys: RefCell<Vec<PersistResourceKey>>,
    positions: RefCell<Vec<[f32; 3]>>,
}

impl AddModelEnv for Env {
    fn model_class(&self, _occ: &Rc<dyn OccupantInterface>) -> u32 {
        0
    }
    fn animated_model(&self, _key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        unreachable!("a plain model class has no animation")
    }
    fn res_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        self.keys.borrow_mut().push(*key);
        Some(self.res.clone())
    }
    fn view_scale(&self) -> f32 {
        1.0
    }
    fn min_model_size(&self) -> f32 {
        0.0
    }
    fn place_holder(
        &self,
        _: &Rc<dyn OccupantInterface>,
        _: i32,
        _: i32,
        _: i32,
        _: bool,
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        unreachable!("every model resource is found")
    }
    fn find_model_transform(
        &self,
        _holder: &dyn PropertyHolderInterface,
        _use_rotation: bool,
        _rotation: i32,
        pos: &[f32; 3],
        _offset: Option<&[f32; 3]>,
        _out: &mut Transform,
    ) {
        self.positions.borrow_mut().push(*pos);
    }
    fn use_occupant_cache(&self) -> bool {
        self.cache
    }
}

/// A texture factory whose bindings all describe the day texture in the base-game group and that finds only the night
/// texture by id.
struct Textures;
impl Object for Textures {}
impl FakeTextureBindingFactoryInterface for Textures {
    fn get_binding_info(&self, _binding: &TextureBindingRef, out: &mut TextureBindingInfo) {
        out.group = 0x1abe_787d;
        out.instance = DAY;
    }
    fn get_binding_by_id(&self, id: u32) -> Option<Rc<TextureBindingRef>> {
        (id == NIGHT).then(|| Rc::new(TextureBindingRef::standalone(vec![])))
    }
}

/// A recording placement world: the open city's rules (`LotDeveloper`, cache) or a tile's (`FromSavedLot`, no
/// cache), at night or by day.
struct World {
    env: Env,
    rule: FoundationRule,
    lights: Option<TileLotStateEnv>,
}

impl World {
    fn new(rule: FoundationRule, night: bool) -> World {
        let tile = rule == FoundationRule::FromSavedLot;
        World {
            env: Env {
                res: Rc::new(Res::default()),
                cache: !tile,
                keys: RefCell::new(Vec::new()),
                positions: RefCell::new(Vec::new()),
            },
            rule,
            lights: night.then(|| TileLotStateEnv { textures: Some(Rc::new(Textures)) }),
        }
    }
}

impl PlacementWorld for World {
    fn add_model_env(&self) -> &dyn AddModelEnv {
        &self.env
    }
    fn foundation_rule(&self) -> FoundationRule {
        self.rule
    }
    fn night_lights(&self) -> Option<&dyn LotStateEnv> {
        self.lights.as_ref().map(|l| l as &dyn LotStateEnv)
    }
}

/// An occupant of the fake kind with a real, never shown, placeable object: as a saved occupant read from a
/// neighbouring city's save is, before anything inserts it anywhere.
struct Placed {
    base: Rc<FakeOccupant>,
    po: RefCell<Option<Rc<dyn PlaceableObject3DInterface>>>,
}

impl Object for Placed {
    framework::interfaces! { Placed { dyn av_api::OccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for Placed {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.base.holder.clone())
    }
    fn get_type(&self) -> u32 {
        self.base.ty
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = self.base.position.get();
    }
    fn get_bounding_city_cells(&self, out: &mut GridRect<i32>) {
        *out = self.base.cells.get();
    }
    fn is_flag_set(&self, flag: u32) -> bool {
        self.base.flags.get() & flag != 0
    }
    fn get_flags(&self) -> u32 {
        self.base.flags.get()
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        self.po.borrow().clone()
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        let po = self
            .po
            .borrow_mut()
            .get_or_insert_with(|| {
                ::av_lib::placeable_object::PlaceableObject3D::new() as Rc<dyn PlaceableObject3DInterface>
            })
            .clone();
        Some(po)
    }
}

/// A saved occupant of `kind` at cell (3, 5) with one model (its RKT0 key) and the given extra properties.
fn saved_occupant(kind: u32, extra: &[(u32, FakeValue)]) -> Rc<dyn OccupantInterface> {
    let base = FakeOccupant::at_cell(kind, 3, 5)
        .with(0x2781_2820, FakeValue::Uint32s(vec![MODEL_TYPE, MODEL_GROUP, MODEL_INSTANCE]));
    for (id, v) in extra {
        base.holder.set(*id, v.clone());
    }
    base.flags.set(0);
    Rc::new(Placed { base, po: RefCell::new(None) })
}

/// The models a placeable object holds, in order.
fn held(occ: &Rc<dyn OccupantInterface>) -> Vec<Rc<dyn ModelInstanceInterface>> {
    let Some(po) = occ.get_placeable_object() else { return Vec::new() };
    let n = po.get_model_count().cast_unsigned();
    let mut models = vec![None; n as usize];
    let mut count = n;
    po.get_models(&mut models, &mut count);
    models.into_iter().flatten().collect()
}

/// Behaviour: the open city's world is the game's model environment with the instance cache and the lot
/// developer's foundations, and [`ModelMaker::load_models_into`] makes the models from the occupant's own model
/// ids, at its position, with the building, flora and prop model properties the original sets, in the original's
/// order. The tile's world never uses the cache and leaves foundations to the save.
/// Why: the open city must place every model exactly as before the seamless region existed (determinism and the
/// differential suite); only a neighbouring tile takes the new path.
#[test]
fn live_path_unchanged() {
    let mm = ModelMaker::new();
    let live = mm.live_world();
    assert_eq!(live.foundation_rule(), FoundationRule::LotDeveloper);
    assert!(live.add_model_env().use_occupant_cache(), "the open city keeps its model instance cache");
    assert!(live.night_lights().is_none(), "the open city lights its buildings through their own lit state");

    for (kind, property) in [(KIND_BUILDING, 0x40), (KIND_FLORA, FLORA_MODEL_PROPERTY), (KIND_PROP, 0x20)] {
        let world = World::new(FoundationRule::LotDeveloper, false);
        let occ = saved_occupant(kind, &[]);
        let mut sunk = Vec::new();
        let made = mm.load_models_into(&occ, 2, 1, kind, &world, &mut |m| sunk.push(m.clone()));
        assert!(made, "{kind:#x}: the model got in");
        assert_eq!(
            *world.env.keys.borrow(),
            [PersistResourceKey { type_id: MODEL_TYPE, group_id: MODEL_GROUP, instance_id: MODEL_INSTANCE }],
            "{kind:#x}: the RKT0 key is looked up once"
        );
        assert_eq!(*world.env.positions.borrow(), [[3.0 * 16.0 + 8.0, 0.0, 5.0 * 16.0 + 8.0]]);
        let models = held(&occ);
        assert_eq!(models.len(), 1, "{kind:#x}: the placeable object holds the model");
        assert_eq!(sunk.len(), 1);
        assert!(Rc::ptr_eq(&models[0], &sunk[0]));
        assert_eq!(models[0].get_properties() & property, property, "{kind:#x}: the original's model property");
    }
}

/// Behaviour: a neighbouring tile's occupant gets its models handed to the sink and kept by its own placeable
/// object; nothing is inserted into the renderer or the occupant manager, the instance cache is not asked, and no
/// foundation is requested from the lot developer (the model maker has none here: asking would panic).
/// Why: the tile's occupants are drawn only into the tile's captured scene; a model inserted into the live renderer
/// or occupant manager would be drawn, picked and simulated as part of the open city.
#[test]
fn neighbor_models_go_to_sink_only() {
    let renderer = Rc::new(Renderer::default());
    let om = Rc::new(FakeOccupantManager::new());
    let _w = av_testkit::World::builder()
        .renderer(renderer.clone() as Rc<dyn Render3DInterface>)
        .occupant_manager(om.clone() as Rc<dyn OccupantManagerInterface>)
        .build();
    let mm = ModelMaker::new();
    let world = World::new(FoundationRule::FromSavedLot, false);
    let mut sunk: Vec<Rc<dyn ModelInstanceInterface>> = Vec::new();
    for kind in [KIND_BUILDING, KIND_FLORA, KIND_PROP] {
        let occ = saved_occupant(kind, &[]);
        assert!(mm.load_tile_occupant_models(&occ, 2, 1, &world, &mut |m| sunk.push(m.clone())));
        assert_eq!(held(&occ).len(), 1, "{kind:#x}: its own placeable object keeps the model");
    }
    assert_eq!(sunk.len(), 3, "every model reached the sink");
    assert_eq!(world.env.res.made.borrow().len(), 3, "each model is a fresh instance");
    assert_eq!(renderer.inserted.get(), 0, "no model reached the renderer");
    assert!(om.inserted.borrow().is_empty(), "no occupant reached the occupant manager");
    assert!(!world.env.use_occupant_cache());
}

/// A renderer that counts the models inserted into it.
#[derive(Default)]
struct Renderer {
    inserted: Cell<u32>,
}
impl Object for Renderer {}
impl FakeRender3DInterface for Renderer {
    fn insert_model(&self, _model: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        self.inserted.set(self.inserted.get() + 1);
        true
    }
}

/// Behaviour: a tile drawn at night gives every building's materials their night texture (the day instance +
/// 0x8000) as a second layer, without asking whether the building is lit; a prop gets it only with its night-lit
/// property; by day nothing changes. The open city's lit-state path would leave these occupants dark: they are not
/// lit buildings of the open city.
/// Why: a neighbouring city's lit flags are the state it was saved in, not tonight's; the seamless region shows every
/// neighbouring building lit at night, as the original's region thumbnails do.
#[test]
fn night_tile_lights_every_building() {
    let mm = ModelMaker::new();
    let night = World::new(FoundationRule::FromSavedLot, true);
    let day = World::new(FoundationRule::FromSavedLot, false);
    let lit_prop = [(PROP_NIGHT_LIT, FakeValue::Bool(true))];

    let layers = |world: &World, kind: u32, extra: &[(u32, FakeValue)]| {
        let occ = saved_occupant(kind, extra);
        assert!(mm.load_tile_occupant_models(&occ, 2, 1, world, &mut |_| {}));
        let made = world.env.res.made.borrow().last().cloned().expect("a model");
        let m = made.material();
        (m.layer_count, m.layers[1].texture_id, m.layers[1].binding.is_some())
    };

    assert_eq!(layers(&night, KIND_BUILDING, &[]), (2, NIGHT, true), "a building at night");
    assert_eq!(layers(&night, KIND_PROP, &lit_prop), (2, NIGHT, true), "a night-lit prop at night");
    assert_eq!(layers(&night, KIND_PROP, &[]).0, 1, "a prop without the night-lit property stays dark");
    assert_eq!(layers(&night, KIND_FLORA, &[]).0, 1, "flora has no night texture");
    assert_eq!(layers(&day, KIND_BUILDING, &[]).0, 1, "by day a building keeps its day texture only");

    let occ = saved_occupant(KIND_BUILDING, &[]);
    assert!(mm.load_tile_occupant_models(&occ, 2, 1, &day, &mut |_| {}));
    let po = occ.get_placeable_object().expect("placeable object");
    let lit = ModelMaker::apply_night_textures(&TileLotStateEnv { textures: Some(Rc::new(Textures)) }, &occ, &po);
    assert!(lit, "the public night-texture apply lights a building already placed");
    assert!(
        !mm.apply_lit_state(&TileLotStateEnv { textures: Some(Rc::new(Textures)) }, &occ, &po),
        "the open city's lit-state path leaves an occupant that is no lit building dark"
    );
}

const DAY_LAMP: u32 = 0x0000_5500;
const LIT_LAMP: u32 = 0x0000_5501;

/// A saved street-lamp prop: a prop occupant with a state, whose models are chosen by that state (RKT4: state 0
/// shows the day lamp, state 1 the lamp with its light pool).
struct Lamp {
    me: std::rc::Weak<Lamp>,
    base: Rc<FakeOccupant>,
    po: RefCell<Option<Rc<dyn PlaceableObject3DInterface>>>,
    state: Cell<u32>,
}

impl Lamp {
    /// A lamp saved in `state`, with the night-state property set when `night_state`.
    fn new(state: u32, night_state: bool) -> Rc<Lamp> {
        let rkt4 = vec![
            0,
            0,
            0,
            0,
            0x2781_2820,
            MODEL_TYPE,
            MODEL_GROUP,
            DAY_LAMP,
            1,
            0,
            0,
            0,
            0x2781_2820,
            MODEL_TYPE,
            MODEL_GROUP,
            LIT_LAMP,
        ];
        let base = FakeOccupant::at_cell(KIND_PROP, 3, 5).with(0x2781_2824, FakeValue::Uint32s(rkt4));
        if night_state {
            base.holder.set(PROP_NIGHT_STATE_CHANGE, FakeValue::Uint8(1));
        }
        base.flags.set(0);
        Rc::new_cyclic(|me| Lamp { me: me.clone(), base, po: RefCell::new(None), state: Cell::new(state) })
    }
}

impl Object for Lamp {
    framework::interfaces! { Lamp { dyn av_api::OccupantInterface, dyn av_api::PropOccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for Lamp {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.base.holder.clone())
    }
    fn as_prop_occupant(&self) -> Option<Rc<dyn PropOccupantInterface>> {
        self.me.upgrade().map(|l| l as Rc<dyn PropOccupantInterface>)
    }
    fn get_type(&self) -> u32 {
        self.base.ty
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = self.base.position.get();
    }
    fn get_bounding_city_cells(&self, out: &mut GridRect<i32>) {
        *out = self.base.cells.get();
    }
    fn is_flag_set(&self, flag: u32) -> bool {
        self.base.flags.get() & flag != 0
    }
    fn get_flags(&self) -> u32 {
        self.base.flags.get()
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        self.po.borrow().clone()
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        let po = self
            .po
            .borrow_mut()
            .get_or_insert_with(|| {
                ::av_lib::placeable_object::PlaceableObject3D::new() as Rc<dyn PlaceableObject3DInterface>
            })
            .clone();
        Some(po)
    }
}

impl FakePropOccupantInterface for Lamp {
    fn get_orientation(&self) -> u32 {
        0
    }
    fn set_state(&self, state: u32) {
        self.state.set(state);
    }
    fn get_state(&self) -> u32 {
        self.state.get()
    }
}

/// Behaviour: a neighbouring city's street lamp (a prop with the night-state property) is switched to its night
/// state at night and back to its day state by day, whatever state it was saved in, so its lit model (the lamp with
/// its pool of light on the road) is drawn at night and its plain model by day. A prop without that property keeps
/// the state it was saved in. Buildings and night-lit props still get their night textures alongside.
/// Why: the open city's prop developer switches these lamps at nightfall and daybreak; nothing did it for a
/// neighbour, so each lamp kept its saved (usually daytime) state and every neighbouring road stayed dark at night.
#[test]
fn night_tile_turns_street_lamps_on() {
    let mm = ModelMaker::new();
    let last_key = |world: &World| world.env.keys.borrow().last().map(|k| k.instance_id);
    let place = |lamp: &Rc<Lamp>, world: &World| {
        let occ = lamp.clone() as Rc<dyn OccupantInterface>;
        assert!(mm.load_tile_occupant_models(&occ, 2, 1, world, &mut |_| {}));
    };

    let night = World::new(FoundationRule::FromSavedLot, true);
    let saved_by_day = Lamp::new(0, true);
    place(&saved_by_day, &night);
    assert_eq!(saved_by_day.state.get(), 1, "at night the lamp is switched on");
    assert_eq!(last_key(&night), Some(LIT_LAMP), "its lit model is drawn");

    let day = World::new(FoundationRule::FromSavedLot, false);
    let saved_by_night = Lamp::new(1, true);
    place(&saved_by_night, &day);
    assert_eq!(saved_by_night.state.get(), 0, "by day the lamp is switched off");
    assert_eq!(last_key(&day), Some(DAY_LAMP), "its plain model is drawn");

    let plain = World::new(FoundationRule::FromSavedLot, true);
    let no_night_state = Lamp::new(0, false);
    place(&no_night_state, &plain);
    assert_eq!(no_night_state.state.get(), 0, "a prop without the night-state property keeps its saved state");
    assert_eq!(last_key(&plain), Some(DAY_LAMP));

    let lit = World::new(FoundationRule::FromSavedLot, true);
    for (kind, extra) in [(KIND_BUILDING, vec![]), (KIND_PROP, vec![(PROP_NIGHT_LIT, FakeValue::Bool(true))])] {
        let occ = saved_occupant(kind, &extra);
        assert!(mm.load_tile_occupant_models(&occ, 2, 1, &lit, &mut |_| {}));
        let m = lit.env.res.made.borrow().last().cloned().expect("a model").material();
        assert_eq!((m.layer_count, m.layers[1].texture_id), (2, NIGHT), "{kind:#x}: its windows are lit at night");
    }
}
