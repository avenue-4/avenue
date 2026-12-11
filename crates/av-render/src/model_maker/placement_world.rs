//! The worlds an occupant's models are placed in. The open city's occupants are placed by the game's own model
//! environment, through [`LiveWorld`]; the saved occupants of a neighbouring city, drawn by the seamless region, are
//! placed by [`TileWorld`] against that city's own terrain, with fresh model instances that go only to the caller's
//! sink: never to the renderer, the occupant manager or the background loader.

use super::*;
use ::av_terrain::overlay_manager::OverlayManager;

/// Whether a building's first model asks the lot developer for the foundation under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundationRule {
    /// The open city: a building without a foundation under it gets one from the lot developer when its lot needs
    /// it.
    LotDeveloper,
    /// A neighbouring city: the foundation is whatever the city's save holds; nothing is added.
    FromSavedLot,
}

/// Where the models of an occupant are made and what they are placed with.
pub trait PlacementWorld {
    /// The environment [`ModelMaker::add_model_with`] makes each model through.
    fn add_model_env(&self) -> &dyn AddModelEnv;
    /// What a building's first model does about its foundation.
    fn foundation_rule(&self) -> FoundationRule;
    /// When the world is drawn at night with every building lit, what night textures are looked up through;
    /// `None` by day and for the open city, whose buildings light up through their own lit state.
    fn night_lights(&self) -> Option<&dyn LotStateEnv> {
        None
    }
    /// Makes the shadow of an occupant whose models were just made, as the open city's model loaders do after
    /// loading a building, a flora or a building-style prop. The open city's world leaves it to those loaders, so by
    /// default nothing is made here.
    fn make_shadow(&self, _mm: &ModelMaker, _occ: &Rc<dyn OccupantInterface>, _zoom: i32, _rotation: i32) {}
}

/// The open city's world: the game's model environment and lot developer, exactly as `AddModel` uses them.
pub struct LiveWorld<'a> {
    pub(super) env: LiveAddModelEnv<'a>,
}

impl PlacementWorld for LiveWorld<'_> {
    fn add_model_env(&self) -> &dyn AddModelEnv {
        &self.env
    }
    fn foundation_rule(&self) -> FoundationRule {
        FoundationRule::LotDeveloper
    }
}

/// The model environment of a neighbouring tile: the game's model resources, sizes and placeholders, with each
/// model set on the tile's own terrain and never taken from the open city's instance cache.
struct TileAddModelEnv<'a> {
    live: LiveAddModelEnv<'a>,
    terrain: Rc<dyn TerrainInterface>,
}

impl AddModelEnv for TileAddModelEnv<'_> {
    fn model_class(&self, occ: &Rc<dyn OccupantInterface>) -> u32 {
        self.live.model_class(occ)
    }
    fn animated_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        self.live.animated_model(key)
    }
    fn res_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        self.live.res_model(key)
    }
    fn view_scale(&self) -> f32 {
        self.live.view_scale()
    }
    fn min_model_size(&self) -> f32 {
        self.live.min_model_size()
    }
    fn place_holder(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        base_rotation: i32,
        use_rotation_only: bool,
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.live.place_holder(occ, zoom, rotation, base_rotation, use_rotation_only)
    }
    fn find_model_transform(
        &self,
        holder: &dyn PropertyHolderInterface,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
        out: &mut Transform,
    ) {
        let mut follow = false;
        prop_bool(holder, 0x69f1_4d33, &mut follow);
        let q = TileTransformQueries { live: &self.live, terrain: &self.terrain };
        ModelMaker::find_model_transform_with(&q, follow, use_rotation, rotation, pos, offset, out);
    }
    fn use_occupant_cache(&self) -> bool {
        false
    }
}

/// The transform queries of a neighbouring tile: the open view's yaw, the tile's terrain for hiding and face
/// normals, and no traffic network (a model that follows the network keeps its saved position).
struct TileTransformQueries<'a> {
    live: &'a LiveAddModelEnv<'a>,
    terrain: &'a Rc<dyn TerrainInterface>,
}

impl ModelTransformQueries for TileTransformQueries<'_> {
    fn view_yaw(&self) -> f32 {
        let vu = self.live.mm.view_utilities.borrow().clone().expect("+0x28 SC4ViewUtilities");
        crate::view_utilities::with_view_utilities(&vu, |vu| vu.rotation_angle)
    }
    fn find_network_occupant(&self, _pos: &[f32; 3], _types: u32, _is_active: bool) -> bool {
        false
    }
    fn network_normal(&self, _x: f32, _z: f32) -> Vector3 {
        Vector3 { x: 0.0, y: 1.0, z: 0.0 }
    }
    fn is_point_hidden(&self, x: f32, z: f32) -> bool {
        self.terrain.is_point_hidden(x, z)
    }
    fn face_normal(&self, x: f32, z: f32, out: &mut Vector3) {
        self.terrain.get_face_normal(x, z, out);
    }
}

/// A neighbouring city's world: its tile's terrain, its saved foundations, whether it is drawn at night, and the
/// tile's overlay manager its occupants' shadows go to.
pub struct TileWorld<'a> {
    env: TileAddModelEnv<'a>,
    night: bool,
    lights: TileLotStateEnv,
    shadows: Option<Rc<OverlayManager>>,
}

impl PlacementWorld for TileWorld<'_> {
    fn add_model_env(&self) -> &dyn AddModelEnv {
        &self.env
    }
    fn foundation_rule(&self) -> FoundationRule {
        FoundationRule::FromSavedLot
    }
    fn night_lights(&self) -> Option<&dyn LotStateEnv> {
        self.night.then_some(&self.lights as &dyn LotStateEnv)
    }
    fn make_shadow(&self, mm: &ModelMaker, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32) {
        if let Some(overlays) = &self.shadows {
            let env = TileShadowEnv { live: LiveShadowEnv { mm }, env: &self.env, overlays };
            mm.create_occupant_shadow_with(&env, occ, zoom, rotation);
        }
    }
}

/// The shadow environment of a neighbouring tile: the open city's model resources and render settings, each shadow
/// set on the tile's own terrain and added to the tile's own overlay manager, never kept in the open city's
/// per-occupant cache.
struct TileShadowEnv<'a> {
    live: LiveShadowEnv<'a>,
    env: &'a TileAddModelEnv<'a>,
    overlays: &'a Rc<OverlayManager>,
}

impl ShadowEnv for TileShadowEnv<'_> {
    fn model_instance_id(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rot: i32,
        orient: i32,
        is_active: bool,
        ty: &mut u32,
        group: &mut u32,
    ) -> u32 {
        self.live.model_instance_id(occ, zoom, rot, orient, is_active, ty, group)
    }
    fn res_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        self.live.res_model(key)
    }
    fn view_scale(&self) -> f32 {
        self.live.view_scale()
    }
    fn render_level(&self) -> i32 {
        self.live.render_level()
    }
    fn shadow_min_size(&self) -> f32 {
        self.live.shadow_min_size()
    }
    fn find_model_transform(
        &self,
        holder: &dyn PropertyHolderInterface,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
        out: &mut Transform,
    ) {
        self.env.find_model_transform(holder, use_rotation, rotation, pos, offset, out);
    }
    fn transform_bounding_box(&self, t: &Transform, b: &mut BoundingBox) {
        self.live.transform_bounding_box(t, b);
    }
    fn mesh_vertex_count(&self, mesh: *mut ModelMesh) -> u32 {
        self.live.mesh_vertex_count(mesh)
    }
    fn extract_elements(&self, mesh: *mut ModelMesh, n: u32, verts: &mut [Vector3], uvs: &mut [Vector2]) {
        self.live.extract_elements(mesh, n, verts, uvs);
    }
    fn has_shadow_target(&self) -> bool {
        true
    }
    fn add_shadow(
        &self,
        tex: Option<&TextureBindingRef>,
        n: i32,
        verts: &[Vector3],
        uvs: &[Vector2],
        bbox: &BoundingBox,
        t: &Transform,
    ) -> i32 {
        let b = tex.map(|b| Rc::new(b.add_ref()));
        self.overlays.add_shadow_impl(b, n, verts, uvs, bbox, t).cast_signed()
    }
    fn use_occupant_cache(&self) -> bool {
        false
    }
}

/// The lot-state environment of a neighbouring tile: night textures come from the game's texture factory, and
/// nothing is told the models changed (they are not in the renderer).
pub struct TileLotStateEnv {
    pub(super) textures: Option<Rc<dyn TextureBindingFactoryInterface>>,
}

impl LotStateEnv for TileLotStateEnv {
    fn change_models(&self, _occ: &Rc<dyn OccupantInterface>, _kind: u32, _mode: i32) {}
    fn rebuild_dynamic_texture(&self, _index: i32) {}
    fn texture_binding_factory(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>> {
        self.textures.clone()
    }
    fn dynamic_texture_strength(&self) -> u32 {
        0
    }
}

/// Occupant type of buildings.
pub const KIND_BUILDING: u32 = 0x2781_28a0;
/// Occupant type of props.
pub const KIND_PROP: u32 = 0xa823_821e;
/// Occupant type of flora.
pub const KIND_FLORA: u32 = 0x7475_8926;
/// Occupant type of network pieces, plain and prebuilt.
pub const KIND_NETWORK: u32 = 0xc772_bf98;
/// Occupant type of lot base textures.
pub const KIND_LOT_BASE_TEXTURE: u32 = 0x497f_6d9d;
/// The prop property that makes a prop light up at night with its lot.
pub const PROP_NIGHT_LIT: u32 = 0x4a9f_188b;
/// The prop property (a byte, 1 when set) that switches a prop to its night state at nightfall and back to its day
/// state at daybreak: state 1 shows its lit model, such as a street lamp with its pool of light on the road.
pub const PROP_NIGHT_STATE_CHANGE: u32 = 0x49c9_c93c;

/// Gives a neighbouring city's night-state prop the state the open city's prop developer gives its own at this hour:
/// 1 at night, 0 by day. A neighbouring city counts as powered, as its buildings count as lit. The prop was read
/// from a save and never set up in the open city, so the change reaches nothing but its own models. It is set on
/// every placement, day or night, as the same occupants serve a tile's day and night scenes.
fn set_tile_prop_night_state(occ: &Rc<dyn OccupantInterface>, night: bool) {
    let Some(h) = occ.as_property_holder() else { return };
    let mut switches = 0u8;
    if av_iface::get_property_value(&*h, PROP_NIGHT_STATE_CHANGE, &mut switches)
        && switches == 1
        && let Some(prop) = occ.as_prop_occupant()
    {
        prop.set_state(u32::from(night));
    }
}

/// Whether a prop lights up at night: its night-lit property is set. A neighbouring city has every building lit at
/// night, so the lot's building, which the open city also asks, is lit by definition.
fn prop_is_night_lit(occ: &Rc<dyn OccupantInterface>) -> bool {
    let Some(h) = occ.as_property_holder() else { return false };
    let Some(prop) = h.get_property(PROP_NIGHT_LIT) else { return false };
    let v = prop.get_property_value_mut();
    // SAFETY: AsBool returns the address of the bool inside the live variant; `as_ref` maps a null address to `None`.
    unsafe { v.as_bool().as_ref() }.copied().unwrap_or(false)
}

/// Hands every model of the occupant's placeable object to `sink`; answers whether there was one.
fn sink_placeable_models(
    occ: &Rc<dyn OccupantInterface>,
    sink: &mut dyn FnMut(&Rc<dyn ModelInstanceInterface>),
) -> bool {
    let Some(po) = occ.get_placeable_object() else { return false };
    let n = po.get_model_count().cast_unsigned();
    if n == 0 {
        return false;
    }
    let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; n as usize];
    let mut count = n;
    po.get_models(&mut models, &mut count);
    let mut any = false;
    for m in models.iter().take(count as usize).flatten() {
        sink(m);
        any = true;
    }
    any
}

impl ModelMaker {
    /// The world of a neighbouring tile whose terrain is `terrain`, drawn at night when `night`, with night textures
    /// from `textures` and its occupants' shadows added to `shadows` (the tile's overlay manager 0).
    #[must_use]
    pub fn tile_world(
        &self,
        terrain: Rc<dyn TerrainInterface>,
        night: bool,
        textures: Option<Rc<dyn TextureBindingFactoryInterface>>,
        shadows: Option<Rc<OverlayManager>>,
    ) -> TileWorld<'_> {
        TileWorld {
            env: TileAddModelEnv { live: LiveAddModelEnv { mm: self }, terrain },
            night,
            lights: TileLotStateEnv { textures },
            shadows,
        }
    }

    /// At night, gives a neighbouring city's network piece its night textures when the open city would show it
    /// lit: the network manager lights every piece that can be lit (bridges) at nightfall, and a prebuilt piece
    /// takes the night state when it is set up, so at night both are lit. By day, or for a piece neither rule
    /// lights, nothing changes. Answers whether a night texture was applied.
    pub fn light_tile_network_piece(
        occ: &Rc<dyn OccupantInterface>,
        prebuilt: bool,
        world: &dyn PlacementWorld,
    ) -> bool {
        let Some(env) = world.night_lights() else { return false };
        let lit = occ.as_network_occupant().is_some_and(|n| prebuilt || n.can_be_lit());
        match occ.get_placeable_object() {
            Some(po) if lit => Self::apply_night_textures(env, occ, &po),
            _ => false,
        }
    }

    /// Makes the models of a neighbouring city's saved occupant for `zoom` and `rotation` and hands each to `sink`,
    /// as the open city's model maker makes them for the same type: buildings, flora and building-style props
    /// through [`Self::load_models_into`], network pieces through their own model instances, lot base textures
    /// through their cell texture models. At night every building, and every prop with the night-lit property,
    /// gets its night textures, and every prop with the night-state property (a street lamp) is switched to its lit
    /// model; by day such a prop shows its day model. Buildings, flora and building-style props cast their shadows into the tile's own
    /// overlay manager, as the open city's loaders make them after loading the same occupants; nothing reaches the
    /// renderer, the occupant manager or the background loader. Answers whether any model was made.
    pub fn load_tile_occupant_models(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        world: &dyn PlacementWorld,
        sink: &mut dyn FnMut(&Rc<dyn ModelInstanceInterface>),
    ) -> bool {
        let kind = occ.get_type();
        let shadow = |occ: &Rc<dyn OccupantInterface>| world.make_shadow(self, occ, zoom, rotation);
        let light = |occ: &Rc<dyn OccupantInterface>| {
            if let Some(env) = world.night_lights()
                && let Some(po) = occ.get_placeable_object()
            {
                Self::apply_night_textures(env, occ, &po);
            }
        };
        match kind {
            KIND_BUILDING => {
                let made = self.load_models_into(occ, zoom, rotation, kind, world, sink);
                if made {
                    shadow(occ);
                    light(occ);
                }
                made
            }
            KIND_FLORA => {
                let made = self.load_models_into(occ, zoom, rotation, kind, world, sink);
                if made {
                    shadow(occ);
                }
                made
            }
            KIND_PROP => {
                set_tile_prop_night_state(occ, world.night_lights().is_some());
                let made = ::av_networks::model_maker_utility::occupant_uses_building_style_models(&**occ)
                    && self.load_models_into(occ, zoom, rotation, kind, world, sink);
                if made {
                    shadow(occ);
                    if prop_is_night_lit(occ) {
                        light(occ);
                    }
                }
                made
            }
            KIND_NETWORK => {
                let _ = occ.get_or_create_placeable_object();
                Self::load_network_models_by(&**occ, zoom, rotation, |_, _| {});
                sink_placeable_models(occ, sink)
            }
            KIND_LOT_BASE_TEXTURE => {
                let Some(t) = occ.as_lot_base_texture_occupant() else { return false };
                t.load_models(false);
                t.update_vertex_altitudes(false, true, None);
                sink_placeable_models(occ, sink)
            }
            _ => false,
        }
    }
}
