//! Text decal occupant: a label painted on the terrain. A prop occupant whose text is rendered by the glyph texture manager into a cached string texture, drawn as two decals, one in each of the terrain view's overlay managers of the label's kind.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::{
    CachedStringTextureInterface, EngineString, IStream, OStream, OccupantInterface, OverlayManagerInterface,
    TerrainViewOverlayManagerType, Vector2, Vector3,
};
use framework::message2::{Message2, MessageServer2Interface, TargetRef};

use crate::prop_occupant::PropOccupant;
use framework::cast::*;

/// The text decal occupant interface (`TextDecalOccupantInterface`), queried by its IID.
pub const IID_TEXT_DECAL_OCCUPANT: u32 = 0x2b3b_7d86;
/// Class id reported by `GetCLSID`.
pub const CLSID_TEXT_DECAL_OCCUPANT: u32 = 0x8b79_c707;
/// The prop type `init` assigns to labels (`-881225317`).
pub const TEXT_DECAL_PROP_TYPE: u32 = 0xcb79_919b;
/// Rebuild the decal (`DoMessage` `-1497917950`).
pub const MSG_TEXT_DECAL_UPDATE: u32 = <msg::ViewChanged as MessageId>::ID;
/// The sign/label visibility message (`DoMessage` `114144859`).
pub const MSG_TEXT_DECAL_VISIBILITY: u32 = <msg::ViewFilterChanged as MessageId>::ID;
/// The overlay managers were rebuilt (`DoMessage` `651370177`).
pub const MSG_TEXT_DECAL_OVERLAYS: u32 = <msg::CityPostInit as MessageId>::ID;
/// The font of the label texture (`UpdateTexture`: `GetCachedStringTexture`(`-870328788`, ...)).
pub const TEXT_DECAL_FONT_ID: u32 = 0xcc1f_d62c;
/// Turns indexed by [view rotation][orientation].
pub const K_TURNS_BY_ROTATION_AND_ORIENTATION: [[f32; 4]; 4] =
    [[0.25, 0.0, 0.125, 0.875], [0.75, 0.0, 0.625, 0.875], [0.75, 0.5, 0.625, 0.375], [0.25, 0.5, 0.125, 0.375]];

/// The faces of the most-derived object the methods hand out: the occupant interface
/// (`OccupantInterface`) and the message target interface.
pub trait TextDecalVirtuals {
    /// The same object as the hooks of its PropOccupant base.
    fn prop_hooks(&self) -> &dyn crate::prop_occupant::PropOccupantVirtuals;
    fn as_occupant(&self) -> Rc<dyn OccupantInterface>;
    fn as_message_target(&self) -> TargetRef;
}

type ViewFilterSeam = Rc<dyn Fn(&Rc<dyn OccupantInterface>) -> Option<bool>>;
type MessageFilterSeam = Rc<dyn Fn(&dyn Message2, &Rc<dyn OccupantInterface>) -> bool>;

thread_local! {
    static VIEW_FILTER: RefCell<Option<ViewFilterSeam>> = const { RefCell::new(None) };
    static MESSAGE_FILTER: RefCell<Option<MessageFilterSeam>> = const { RefCell::new(None) };
}

/// Installs the view filter seam, read from the 3D view's current view filter info: None when
/// the view has no filter, else whether it takes the occupant.
pub fn set_view_filter_seam(f: Option<ViewFilterSeam>) {
    VIEW_FILTER.with(|c| *c.borrow_mut() = f);
}

/// Installs the seam for the filter the 0x6cdb65b message carries (`GetVoid2`, slot 15).
pub fn set_message_filter_seam(f: Option<MessageFilterSeam>) {
    MESSAGE_FILTER.with(|c| *c.borrow_mut() = f);
}

/// Reads the current view filter info from the 3D view via `GetCurrentViewFilterInfo`, then calls slot 3 of the view filter information (a `dyn Any` in av_iface) with the occupant.
fn current_view_filter_includes(occ: &Rc<dyn OccupantInterface>) -> Option<bool> {
    let f = VIEW_FILTER.with(|c| c.borrow().clone());
    if let Some(f) = f {
        f(occ)
    } else {
        // Used by `init` and the 0x26d31ec1 message: the 3D view's current filter info is fetched without checking the view; when it is non-null, its slot 3 is called with the occupant. The info is `dyn Any` in av_iface, held as an `Rc<dyn OccupantFilterInterface>` whose slot 3 that is.
        let info = ctx().view3d().get_current_view_filter_info();
        let info = info?;
        let f = info;
        Some(f.is_occupant_included(Some(occ)))
    }
}

/// `GetVoid2` of the 0x6cdb65b message (slot 15, `**` then slot 3 with the occupant).
fn message_filter_includes(msg: &dyn Message2, occ: &Rc<dyn OccupantInterface>) -> bool {
    let f = MESSAGE_FILTER.with(|c| c.borrow().clone());
    if let Some(f) = f {
        f(msg, occ)
    } else {
        // Reads the filter info from the message's data 2 as a pointer and calls slot 3 with the occupant, with no null check. The sender sets the view's filter info synchronously, placing a pointer to its `Option<Rc<...>>` in data 2. The info is held as `Rc<dyn OccupantFilterInterface>` whose slot 3 that is.
        let p = msg.get_data(2) as *const Option<Rc<av_iface::ViewFilterInformation>>;
        assert!(!p.is_null(), "GetVoid2 of 0x6cdb65b null (dereferenced by the original)");
        // SAFETY: the sender keeps the Option alive for the whole synchronous MessageSend.
        let info = unsafe { (*p).clone() }.expect("cSC4ViewFilterInformation null (called through)");
        let f = info;
        f.is_occupant_included(Some(occ))
    }
}

/// `SL::spMS2` of the av_iface (kept as `dyn Any`).
fn sl_ms2() -> Rc<dyn MessageServer2Interface> {
    ctx().ms2()
}

/// The view rotation, read from the renderer's draw context.
fn renderer_rotation() -> i32 {
    let r = ctx().renderer();
    let dc = r.get_draw_context().expect("SC4DrawContext null (+0x18 read through)");
    dc.view_params.get()[5].cast_signed()
}

/// Geometry computed by `update_decal`, with the float operations kept in a fixed order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalGeometry {
    /// The decal size, `w / h * height * 16`.
    pub width: f32,
    /// The rotation in turns, kTurnsByRotationAndOrientation[rotation][orientation].
    pub turns: f32,
    /// The prop's bounding box.
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
}

/// The geometry part of `UpdateDecal`: the texture size `(w, h)` (u32 converted by `cvtsi2ss`
/// of the zero-extended value), the text height (`text_height`), the position (`position`), the
/// terrain altitude there, the orientation and the view rotation. The half sizes go
/// through `movd` (bits, not a conversion: the original's `f2i`/`i2f` are wrong). Orientation 0
/// lays the text along z (the half width on z), any other along x.
pub fn decal_geometry(
    size: (u32, u32),
    height: f32,
    pos: Vector2,
    altitude: f32,
    orientation: u32,
    rotation: i32,
) -> DecalGeometry {
    let ratio = size.0.to_f32_lossy() / size.1.to_f32_lossy();
    let width = ratio * height * 16.0;
    let half_w = width * 0.5;
    let half_h = height * 16.0 * 0.5;
    let (dx, dz) = if orientation == 0 { (half_h, half_w) } else { (half_w, half_h) };
    let turns = K_TURNS_BY_ROTATION_AND_ORIENTATION[rotation.wrap::<usize>()][orientation as usize];
    DecalGeometry {
        width,
        turns,
        bbox_min: [pos.x - dx, -0.1f32 + altitude, pos.y - dz],
        bbox_max: [pos.x + dx, altitude + 0.1f32, pos.y + dz],
    }
}

/// The `set_text_color` test: a component differs by 0.0001 or more (or is NaN). Components are tested in order, x first.
pub fn text_color_changed(old: Vector3, new: Vector3) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.0001f32;
    !(near(new.x, old.x) && near(new.y, old.y) && near(new.z, old.z))
}

/// TextDecalOccupant.
pub struct TextDecalOccupant {
    /// The base occupant, which carries the bounding box.
    pub prop: PropOccupant,
    /// The displayed string.
    pub text: RefCell<EngineString>,
    /// The height (1).
    pub text_height: Cell<f32>,
    /// The id in the overlay manager (`overlay`) (-1: none).
    pub decal_id: Cell<u32>,
    /// The id in the second overlay manager (`overlay2`) (-1: none).
    pub decal_id2: Cell<u32>,
    /// Label flag: overlay managers 2 and 3 are used instead of 0 and 1.
    pub dynamic: Cell<bool>,
    /// The decal width (100), computed by `UpdateDecal`.
    pub text_width: Cell<f32>,
    /// The (x, z) coordinate.
    pub position: Cell<Vector2>,
    /// The colour, 0..255 (255, 255, 255).
    pub color: Cell<Vector3>,
    /// The opacity (1).
    pub alpha: Cell<f32>,
    /// The orientation, a `TextDecalOrientation` defaulting to 1.
    pub orientation: Cell<u32>,
    /// The rendered text.
    pub texture: RefCell<Option<Rc<dyn CachedStringTextureInterface>>>,
    /// The manager from `GetOverlayManager(2 * dynamic)`.
    pub overlay: RefCell<Option<Rc<dyn OverlayManagerInterface>>>,
    /// The manager from `GetOverlayManager(2 * dynamic + 1)`.
    pub overlay2: RefCell<Option<Rc<dyn OverlayManagerInterface>>>,
}

impl Default for TextDecalOccupant {
    fn default() -> Self {
        Self::new()
    }
}

const NO_DECAL: u32 = u32::MAX;

fn overlay_manager(ty: u32) -> Option<Rc<dyn OverlayManagerInterface>> {
    let view = crate::sl_accessor::terrain_view().expect("SL::TerrainView() null (called through)");
    view.get_overlay_manager(TerrainViewOverlayManagerType(ty))
}

impl TextDecalOccupant {
    /// Constructor: the prop base with a 0.1 bounding box maximum, an empty text, height 1, no decals, static, width 100 at (0, 0), white, alpha 1, orientation 1, and no texture or overlay managers. Allocation is handled by the Rc. Methods that need the most-derived object take it as `this`.
    pub fn new() -> Self {
        let prop = PropOccupant::new();
        prop.bbox_max.set([0.1, 0.1, 0.1]);
        Self {
            prop,
            text: RefCell::new(EngineString::default()),
            text_height: Cell::new(1.0),
            decal_id: Cell::new(NO_DECAL),
            decal_id2: Cell::new(NO_DECAL),
            dynamic: Cell::new(false),
            text_width: Cell::new(100.0),
            position: Cell::new(Vector2 { x: 0.0, y: 0.0 }),
            color: Cell::new(Vector3 { x: 255.0, y: 255.0, z: 255.0 }),
            alpha: Cell::new(1.0),
            orientation: Cell::new(1),
            texture: RefCell::new(None),
            overlay: RefCell::new(None),
            overlay2: RefCell::new(None),
        }
    }

    /// Forwards the reference count increment to the embedded occupant.
    pub fn add_ref(&self) -> u32 {
        self.prop.occ.add_ref()
    }

    /// Forwards the release to the embedded occupant.
    pub fn release(&self) -> u32 {
        self.prop.occ.release()
    }

    /// Returns the embedded occupant as an occupant handle.
    pub fn as_occupant(&self, this: &dyn TextDecalVirtuals) -> Rc<dyn OccupantInterface> {
        this.as_occupant()
    }

    /// Const class id accessor.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_TEXT_DECAL_OCCUPANT
    }

    fn overlay(&self) -> Rc<dyn OverlayManagerInterface> {
        self.overlay.borrow().clone().expect("overlay manager +0x108 null (called through)")
    }

    fn overlay2(&self) -> Rc<dyn OverlayManagerInterface> {
        self.overlay2.borrow().clone().expect("overlay manager +0x110 null (called through)")
    }

    /// Removes each decal from its overlay manager (`RemoveOverlay`) and resets its id to -1.
    pub fn remove_decals(&self) {
        if self.decal_id.get() != NO_DECAL {
            self.overlay().remove_overlay(self.decal_id.get());
            self.decal_id.set(NO_DECAL);
        }
        if self.decal_id2.get() == NO_DECAL {
            return;
        }
        self.overlay2().remove_overlay(self.decal_id2.get());
        self.decal_id2.set(NO_DECAL);
    }

    /// Removes existing decals (`remove_decals`). Without a texture, or with bit 1 (in the renderer) clear, nothing more. Otherwise computes the width and bounding box from the texture size, the text height, the terrain altitude and the view rotation ([`decal_geometry`]), and in each overlay manager calls `AddDecal(texture, position, width, turns)`. When a decal is added, its colour and alpha are applied. Then the occupant manager moves the occupant (`MoveOccupant`, not forced).
    pub fn update_decal(&self, this: &dyn TextDecalVirtuals) {
        self.remove_decals();
        let Some(tex) = self.texture.borrow().clone() else { return };
        let occ = this.as_occupant();
        if !occ.is_flag_set(2) {
            return;
        }
        let (w, h) = tex.get_texture_size();
        let pos = self.position.get();
        let height = self.text_height.get();
        let altitude = ctx().terrain().get_altitude(pos.x, pos.y);
        let rotation = renderer_rotation();
        let g = decal_geometry(
            (w.cast_unsigned(), h.cast_unsigned()),
            height,
            pos,
            altitude,
            self.orientation.get(),
            rotation,
        );
        self.text_width.set(g.width);
        self.prop.bbox_min.set(g.bbox_min);
        self.prop.bbox_max.set(g.bbox_max);
        let color = self.color.get();
        let m = self.overlay();
        let id = m.add_decal_string_texture(Some(&tex), &pos, g.width, g.turns).cast_unsigned();
        self.decal_id.set(id);
        if id != NO_DECAL {
            m.set_overlay_color(id, &color);
            m.set_overlay_alpha(id, self.alpha.get());
        }
        let m2 = self.overlay2();
        let id2 = m2.add_decal_string_texture(Some(&tex), &pos, g.width, g.turns).cast_unsigned();
        self.decal_id2.set(id2);
        if id2 != NO_DECAL {
            m2.set_overlay_color(id2, &color);
            m2.set_overlay_alpha(id2, self.alpha.get());
        }
        ctx().occupant_manager().move_occupant(Some(&occ), false);
    }

    /// Removes decals, then selects the terrain view's overlay managers by index `2 * dynamic + 1` and `2 * dynamic`, taking a reference on each when it changes (releasing the old one). Then `update_decal`.
    pub fn update_overlay_manager(&self, this: &dyn TextDecalVirtuals) {
        self.remove_decals();
        let d = u32::from(self.dynamic.get());
        let m2 = overlay_manager((d << 1) + 1);
        *self.overlay2.borrow_mut() = m2;
        let m = overlay_manager(d << 1);
        *self.overlay.borrow_mut() = m;
        self.update_decal(this);
    }

    /// The `SetFlag(2)` that both Init and the message handler end with: the current view filter
    /// takes this occupant and the prop developer shows labels.
    fn show_if_view_filter_takes(&self, occ: &Rc<dyn OccupantInterface>) {
        if current_view_filter_includes(occ) == Some(true) && ctx().prop_developer().are_signs_and_labels_visible() {
            occ.set_flag(2);
        }
    }

    /// Returns true if already initialized. Otherwise sets the label prop type and runs the prop occupant's init. Unless state bit 1 is set, updates the overlay manager and sets flag 2 when the view filter includes the label. Then subscribes to the three message notifications. Returns true.
    pub fn init(&self, this: &dyn TextDecalVirtuals) -> bool {
        let occ = this.as_occupant();
        if occ.is_initialized() {
            return true;
        }
        self.prop.set_prop_type(TEXT_DECAL_PROP_TYPE);
        self.prop.init(&*occ);
        if self.prop.occ.state_byte() & 2 == 0 {
            self.update_overlay_manager(this);
            self.show_if_view_filter_takes(&occ);
        }
        let ms2 = sl_ms2();
        let target = this.as_message_target();
        ms2.add_notification(&target, MSG_TEXT_DECAL_UPDATE);
        ms2.add_notification(&target, MSG_TEXT_DECAL_VISIBILITY);
        ms2.add_notification(&target, MSG_TEXT_DECAL_OVERLAYS);
        true
    }

    /// Returns true if not initialized. Otherwise removes the three message notifications, removes each overlay manager's decal and releases the manager, releases the texture, and runs the prop occupant's shutdown. Returns true.
    pub fn shutdown(&self, this: &dyn TextDecalVirtuals) -> bool {
        let occ = this.as_occupant();
        if !occ.is_initialized() {
            return true;
        }
        let ms2 = sl_ms2();
        let target = this.as_message_target();
        ms2.remove_notification(&target, MSG_TEXT_DECAL_UPDATE);
        ms2.remove_notification(&target, MSG_TEXT_DECAL_VISIBILITY);
        ms2.remove_notification(&target, MSG_TEXT_DECAL_OVERLAYS);
        let m = self.overlay.borrow_mut().take();
        if let Some(m) = m
            && self.decal_id.get() != NO_DECAL
        {
            m.remove_overlay(self.decal_id.get());
            self.decal_id.set(NO_DECAL);
        }
        let m2 = self.overlay2.borrow_mut().take();
        if let Some(m) = m2
            && self.decal_id2.get() != NO_DECAL
        {
            m.remove_overlay(self.decal_id2.get());
            self.decal_id2.set(NO_DECAL);
        }
        let t = self.texture.borrow_mut().take();
        drop(t);
        self.prop.shutdown(&*occ);
        true
    }

    /// Handles 0xa6b79602 by `update_decal`. 0x26d31ec1 runs `update_overlay_manager` and sets flag 2 when the view filter takes the label. 0x6cdb65b sets bit 1 when the message's filter takes the label and the prop developer shows labels, otherwise clears it (each only on a change). Then the prop occupant's `do_message`.
    pub fn do_message(&self, this: &dyn TextDecalVirtuals, msg: &dyn Message2) -> bool {
        match msg.get_type() {
            MSG_TEXT_DECAL_UPDATE => self.update_decal(this),
            MSG_TEXT_DECAL_OVERLAYS => {
                self.update_overlay_manager(this);
                let occ = this.as_occupant();
                self.show_if_view_filter_takes(&occ);
            }
            MSG_TEXT_DECAL_VISIBILITY => {
                let occ = this.as_occupant();
                let shown = message_filter_includes(msg, &occ) && ctx().prop_developer().are_signs_and_labels_visible();
                if shown {
                    if !occ.is_flag_set(2) {
                        occ.set_flag(2);
                    }
                } else if occ.is_flag_set(2) {
                    occ.clear_flag(2);
                }
            }
            _ => {}
        }
        self.prop.do_message(this.prop_hooks(), msg)
    }

    /// Dynamic labels only: moves each decal to the position.
    pub fn move_decal(&self) {
        if !self.dynamic.get() {
            return;
        }
        let pos = self.position.get();
        if self.decal_id.get() != NO_DECAL {
            self.overlay().move_decal(self.decal_id.get(), &pos);
        }
        if self.decal_id2.get() == NO_DECAL {
            return;
        }
        self.overlay2().move_decal(self.decal_id2.get(), &pos);
    }

    /// Keeps x and z as they are, and calls the prop occupant's `set_position`. Also converts the position to a city cell, which is discarded. Then `update_decal` for static labels or `move_decal` for dynamic ones.
    pub fn set_position(&self, this: &dyn TextDecalVirtuals, p: &[f32; 3]) {
        self.position.set(Vector2 { x: p[0], y: p[2] });
        self.prop.set_position(p);
        let (mut cx, mut cz) = (0i32, 0i32);
        let pos = self.position.get();
        ctx().city().position_to_cell(pos.x, pos.y, &mut cx, &mut cz);
        if self.dynamic.get() {
            self.move_decal();
        } else {
            self.update_decal(this);
        }
    }

    /// Releases the old texture, then gets a cached string texture for the text from the glyph texture manager (id 0xcc1fd62c). With a texture, `update_decal`.
    pub fn update_texture(&self, this: &dyn TextDecalVirtuals) {
        let old = self.texture.borrow_mut().take();
        drop(old);
        let mgr = ctx().glyph_texture_manager();
        let mut out = None;
        mgr.get_cached_string_texture(TEXT_DECAL_FONT_ID, &mut self.text.borrow_mut(), &mut out);
        let got = out.is_some();
        *self.texture.borrow_mut() = out;
        if !got {
            return;
        }
        self.update_decal(this);
    }

    /// Stores the text, then `update_texture`.
    pub fn set_text(&self, this: &dyn TextDecalVirtuals, s: &EngineString) {
        self.text.borrow_mut().copy_from(s);
        self.update_texture(this);
    }

    /// Writes the text into `out`.
    pub fn get_text(&self, out: &mut EngineString) {
        out.copy_from(&self.text.borrow());
    }

    /// Only accepts heights where 0 < h < 8 (compared as double). Then `update_decal`.
    pub fn set_text_height(&self, this: &dyn TextDecalVirtuals, h: f32) {
        let x = f64::from(h);
        if x > 0.0 && x < 8.0 {
            self.text_height.set(h);
            self.update_decal(this);
        }
    }

    /// Changes only when the value differs, then `update_overlay_manager`.
    pub fn set_dynamic(&self, this: &dyn TextDecalVirtuals, b: bool) {
        if self.dynamic.get() == b {
            return;
        }
        self.dynamic.set(b);
        self.update_overlay_manager(this);
    }

    /// Does nothing unless a component changed by 0.0001 ([`text_color_changed`]). Otherwise stores the colour: static labels call `update_decal`, dynamic labels call `SetOverlayColor` on each decal there.
    pub fn set_text_color(&self, this: &dyn TextDecalVirtuals, c: Vector3) {
        if !text_color_changed(self.color.get(), c) {
            return;
        }
        self.color.set(c);
        if !self.dynamic.get() {
            self.update_decal(this);
            return;
        }
        if self.decal_id.get() != NO_DECAL {
            self.overlay().set_overlay_color(self.decal_id.get(), &c);
        }
        if self.decal_id2.get() == NO_DECAL {
            return;
        }
        self.overlay2().set_overlay_color(self.decal_id2.get(), &c);
    }

    /// Does nothing if the alpha is unchanged (a NaN counts as a change). Otherwise stores it: static labels call `update_decal`, dynamic labels call `SetOverlayAlpha` on each decal there.
    pub fn set_alpha(&self, this: &dyn TextDecalVirtuals, a: f32) {
        if self.alpha.get() == a {
            return;
        }
        self.alpha.set(a);
        if !self.dynamic.get() {
            self.update_decal(this);
            return;
        }
        if self.decal_id.get() != NO_DECAL {
            self.overlay().set_overlay_alpha(self.decal_id.get(), a);
        }
        if self.decal_id2.get() == NO_DECAL {
            return;
        }
        self.overlay2().set_overlay_alpha(self.decal_id2.get(), a);
    }

    /// Changes only when the value differs, then `update_decal`.
    pub fn set_orientation(&self, this: &dyn TextDecalVirtuals, o: u32) {
        if self.orientation.get() == o {
            return;
        }
        self.orientation.set(o);
        self.update_decal(this);
    }

    /// Turning bit 1 on is refused while the prop developer hides labels. Otherwise sets the flags on the base occupant. When bit 1 changes: turning it off calls `remove_decals`; turning it on calls `update_decal` (both overlay managers there) or `update_overlay_manager`, then `update_texture` when there is no texture yet and the text is not empty.
    pub fn set_all_flags(&self, this: &dyn TextDecalVirtuals, mut f: u32) {
        let cur = self.prop.occ.get_flags().trunc::<u8>();
        let mut changed = cur ^ (f.trunc::<u8>());
        if (f.trunc::<u8>() & changed) & 2 != 0 {
            let pd = ctx().prop_developer();
            if !pd.are_signs_and_labels_visible() {
                f &= 0xffff_fffd;
                changed = cur ^ (f.trunc::<u8>());
            }
        }
        self.prop.occ.set_all_flags(f);
        if changed & 2 == 0 {
            return;
        }
        if f.trunc::<u8>() & 2 == 0 {
            self.remove_decals();
            return;
        }
        if self.overlay.borrow().is_some() && self.overlay2.borrow().is_some() {
            self.update_decal(this);
        } else {
            self.update_overlay_manager(this);
        }
        if self.texture.borrow().is_some() {
            return;
        }
        if self.text.borrow().strlen() == 0 {
            return;
        }
        self.update_texture(this);
    }

    /// Writes version 3, the prop, then the text, x, z, height, width, x and z again, the colour, the alpha and the orientation byte. Returns whether the stream reports no error.
    pub fn write(&self, this: &dyn TextDecalVirtuals, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        let occ = this.as_occupant();
        if self.prop.write(&*occ, s) {
            s.set_gz_str(&self.text.borrow());
            let p = self.position.get();
            let c = self.color.get();
            s.set_float32(p.x);
            s.set_float32(p.y);
            s.set_float32(self.text_height.get());
            s.set_float32(self.text_width.get());
            s.set_float32(p.x);
            s.set_float32(p.y);
            s.set_float32(c.x);
            s.set_float32(c.y);
            s.set_float32(c.z);
            s.set_float32(self.alpha.get());
            s.set_uint8(self.orientation.get().trunc::<u8>());
        }
        !s.get_error()
    }

    /// Reads the version, the prop, the text, and a dropped dword for versions up to 2, then x, z, height (version 1 stores a u32 that is converted to float), width, x and z again, the colour, the alpha and the orientation byte (zero-extended). Returns whether the stream reports no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if self.prop.read(s) {
            s.get_gz_str(&mut self.text.borrow_mut());
            if ver <= 2 {
                let mut dropped = 0u32;
                s.get_uint32(&mut dropped);
            }
            let mut p = self.position.get();
            s.get_float32(&mut p.x);
            s.get_float32(&mut p.y);
            self.position.set(p);
            if ver == 1 {
                let mut h = 0u32;
                s.get_uint32(&mut h);
                self.text_height.set(h.to_f32_lossy());
            } else {
                let mut h = self.text_height.get();
                s.get_float32(&mut h);
                self.text_height.set(h);
            }
            let mut w = self.text_width.get();
            s.get_float32(&mut w);
            self.text_width.set(w);
            let mut p = self.position.get();
            s.get_float32(&mut p.x);
            s.get_float32(&mut p.y);
            self.position.set(p);
            let mut c = self.color.get();
            s.get_float32(&mut c.x);
            s.get_float32(&mut c.y);
            s.get_float32(&mut c.z);
            self.color.set(c);
            let mut a = self.alpha.get();
            s.get_float32(&mut a);
            self.alpha.set(a);
            let mut o = 0u8;
            s.get_uint8(&mut o);
            self.orientation.set(u32::from(o));
        }
        !s.get_error()
    }
}

/// Teardown releases the two overlay managers, then the texture, then the text and the prop base.
/// The Rust type stands in for the original COM object, with the faces it exposes:
/// the text decal interface, the message target and the occupant interface. Unlike the original
/// game, one Rc answers every face, including the prop occupant and serializable faces. The
/// property-holder faces belong to the base occupant's holder. [`TextDecalOccupant`]
pub struct TextDecalOccupantObject {
    me: Weak<TextDecalOccupantObject>,
    pub decal: TextDecalOccupant,
}

impl TextDecalOccupantObject {
    /// Creates the object as an Rc via [`TextDecalOccupant::new`]. The object passes itself as the hooks of the decal and of its prop occupant.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), decal: TextDecalOccupant::new() })
    }

    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4TextDecalOccupant outside its Rc")
    }
}

impl TextDecalVirtuals for TextDecalOccupantObject {
    fn prop_hooks(&self) -> &dyn crate::prop_occupant::PropOccupantVirtuals {
        self
    }
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me() as Rc<dyn OccupantInterface>
    }
    fn as_message_target(&self) -> TargetRef {
        self.me() as TargetRef
    }
}

impl crate::prop_occupant::PropOccupantVirtuals for TextDecalOccupantObject {
    framework::delegate! { to self.decal.prop.occ;
        fn is_initialized(&self) -> bool;
        fn get_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>>;
    }
    fn has_property(&self, id: u32) -> bool {
        av_iface::PropertyHolderInterface::has_property(&**self.decal.prop.occ.holder(), id)
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.me() as Rc<dyn OccupantInterface>)
    }
    fn as_prop_face(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
        Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
    }
    framework::delegate! { to self.decal.prop;
        fn get_prop_timer_state(&self, mask: av_iface::PropOccupantPropTimerMask) -> bool;
    }
    framework::delegate! { to self.decal.prop, hooks self;
        fn set_state(&self, state: u32);
        fn set_prop_timer_state(&self, mask: av_iface::PropOccupantPropTimerMask, on: bool);
    }
}

impl framework::message2::MessageTarget2Interface for TextDecalOccupantObject {
    /// Message-target entry point, forwarding to `do_message`.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.decal.do_message(self, &**msg)
    }
}

impl av_iface::Object for TextDecalOccupantObject {
    // The text decal IID returns this. Otherwise defers to the prop occupant's query, which covers the message target and occupant interfaces.
    framework::interfaces! { TextDecalOccupantObject {
        dyn av_iface::TextDecalOccupantInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::PropOccupantInterface,
        id crate::prop_occupant::IID_PROP_OCCUPANT_E9793A65 => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn av_iface::Serializable,
        dyn av_iface::OccupantInterface,
        dyn av_iface::Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.decal.prop.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.decal.prop.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Forwards the add-ref to the decal.
            framework::refcount::Op::AddRef => self.decal.add_ref(),
            framework::refcount::Op::Release => self.decal.release(),
            framework::refcount::Op::Get => self.decal.prop.occ.ref_count(),
        }
    }
}

// The prop occupant face, with no method overridden by the decal.
crate::isc4_prop_occupant_face!(TextDecalOccupantObject, decal.prop, decal.prop);

/// The serializable face.
impl av_iface::Serializable for TextDecalOccupantObject {
    framework::delegate! { to self.decal, hooks self;
        fn write(&self, s: &dyn av_iface::OStream) -> bool;
    }
    framework::delegate! { to self.decal;
        fn read(&self, s: &dyn av_iface::IStream) -> bool;
        fn get_gzclsid(&self) -> u32;
    }
}

impl av_iface::TextDecalOccupantInterface for TextDecalOccupantObject {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.me() as Rc<dyn OccupantInterface>)
    }
    framework::delegate! { to self.decal;
        fn get_text(&self, out_string: &mut EngineString);
    }
    framework::delegate! { to self.decal, hooks self;
        fn set_text(&self, text: &mut EngineString);
        fn set_text_height(&self, text_height: f32);
        fn set_dynamic(&self, dynamic: bool);
        fn set_text_color(&self, color: Vector3);
    }
    fn set_orientation(&self, orientation: av_iface::TextDecalOccupant_TextDecalOrientation) {
        self.decal.set_orientation(self, orientation.0);
    }
    fn set_alpha(&self, alpha: f32) {
        self.decal.set_alpha(self, alpha);
    }
}

/// The `OccupantInterface` interface view: this type's own overrides, followed by the prop-occupant implementations of position, bounding box and lot tag, and the base occupant's remaining methods.
impl OccupantInterface for TextDecalOccupantObject {
    fn as_text_decal_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::TextDecalOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::TextDecalOccupantInterface>)
    }
    fn as_prop_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::PropOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::PropOccupantInterface>)
    }
    /// The interface lookup (this, Occupant) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn self_occupant(&self) -> Option<std::rc::Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn OccupantInterface>)
    }
    framework::delegate! { to self.decal, hooks self;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
    }
    framework::delegate! { to self.decal.prop.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn av_iface::PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.decal.prop.get_position(out_position);
    }
    fn set_position(&self, position: &[f32; 3]) {
        self.decal.set_position(self, position);
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        self.decal.prop.get_bounding_box(out_min, out_max);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut av_iface::GridRect<i32>) {
        self.decal.prop.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.decal.prop.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, flags: i32);
        fn can_remove(&self, remove_flags: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.decal.prop.occ.post_occupant_message(self, msg_type, msg_data);
    }
    fn get_highlight(&self) -> i32 {
        self.decal.prop.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
        self.decal.prop.occ.set_highlight(self, highlight, highlight_flag);
    }
    fn set_visibility(&self, visible: bool, enabled: bool) {
        self.decal.prop.occ.set_visibility(self, visible, enabled);
    }
    framework::delegate! { to self.decal.prop.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn av_iface::PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.decal.prop.occ, hooks self;
        fn is_occupant_group(&self, occupant_group: u32) -> bool;
        fn add_occupant_group(&self, group: u32);
        fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.decal.prop.occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, bounding_box: &[u8; 4]);
    }
    framework::delegate! { to self.decal.prop;
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.decal.prop.occ.set_flag(self, flag_bits);
    }
    fn set_all_flags(&self, flags: u32) {
        self.decal.set_all_flags(self, flags);
    }
    fn clear_flag(&self, flag_bits: u32) {
        self.decal.prop.occ.clear_flag(self, flag_bits);
    }
    framework::delegate! { to self.decal.prop.occ;
        fn is_flag_set(&self, flag_bit: u32) -> bool;
        fn get_flags(&self) -> u32;
        fn creation_serial(&self) -> u64;
    }
}

impl Drop for TextDecalOccupant {
    fn drop(&mut self) {
        *self.overlay2.get_mut() = None;
        *self.overlay.get_mut() = None;
        *self.texture.get_mut() = None;
    }
}

#[cfg(test)]
mod tests;

/// Moves the decal position and the prop base box in x and z. Overlay decals are registered when the occupant is
/// initialized, so none exists yet to move.
impl av_iface::world_translate::WorldTranslate for TextDecalOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let p = self.position.get();
        self.position.set(Vector2 { x: p.x + dx, y: p.y + dz });
        self.prop.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn position_and_box_move() {
        let d = TextDecalOccupant::new();
        d.position.set(Vector2 { x: 40.0, y: 56.0 });
        d.prop.set_bounding_box(&[38.0, 10.0, 54.0], &[42.0, 11.0, 58.0]);
        d.translate_world(10, 20);
        let p = d.position.get();
        assert_eq!((p.x, p.y), (200.0, 376.0));
        assert_eq!(d.prop.bbox_min.get(), [198.0, 10.0, 374.0]);
        assert_eq!(d.prop.bbox_max.get(), [202.0, 11.0, 378.0]);
    }
}
