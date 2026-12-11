//! The sign is a prop occupant and a basic model instance: a board of 44 textured vertices, one quad per glyph of the text, the back quad and the edit cursor, all rebuilt by `RebuildModel` from the view's zoom and the glyph sizes.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::{
    AnimationTickManagerInterface, BoundingBox, EngineString, GlyphAndFontInfo, GlyphTextureInfoInterface, GridRect,
    IStream, ModelInstanceInterface, OStream, OccupantInterface, PersistResourceKey, Render3DInterface,
    TextureBindingRef, Transform, Vector3, ViewFilterInformation,
};
use av_scene3d::model::ModelInstanceBasic;
use av_scene3d::packed_render_state::PackedRenderStateBits;
use framework::message2::{Message2, MessageServer2Interface, TargetRef};

use crate::prop_occupant::PropOccupant;
use framework::cast::*;

/// The message `RebuildModel` is notified with (Init/Shutdown, `DoMessage` `cmpl $0xa6b79602`).
pub const MSG_SIGNPOST_REBUILD: u32 = <msg::ViewChanged as MessageId>::ID;
/// The sign/label visibility message handled by `DoMessage`.
pub const MSG_SIGNPOST_VISIBILITY: u32 = <msg::ViewFilterChanged as MessageId>::ID;
/// The animation tick (`DoMessage` `cmpl $0x86ad10ee`).
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// The prop type a fresh sign gets in Init (`-1418527821`).
pub const SIGNPOST_PROP_TYPE: u32 = 0xab72_fbb3;
/// Type and group of the sign textures (Init: `1927110170886082116` = `0x1abe787d_7ab50e44`).
pub const SIGN_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const SIGN_TEXTURE_GROUP: u32 = 0x1abe_787d;
/// Texture IDs for the sign (11 values read from the image); Init uses indices [1..=10].
pub const K_SIGN_TEXTURE_ID: [u32; 11] = [
    0, 0x8b4a6560, 0x8b4a6561, 0x8b4a6562, 0x8b4a6563, 0x8b4a6564, 0x8b4a6565, 0x8b4a6564, 0x8b4a6565, 0x8b4a6566,
    0x8b4a6567,
];
/// Back quad colours, selected by bit 0 of the model instance's properties.
pub const K_BACK_COLOR: [[u8; 4]; 2] = [[0x90, 0xac, 0xbe, 0xff], [0xff, 0xff, 0xff, 0xcc]];
/// Scale per zoom level, indexed by the view's zoom. The last three entries are zeros, which is what an out-of-range zoom would read.
pub const K_SCALE_BY_ZOOM: [f32; 8] = [0.5, 0.75, 1.0, 1.5, 2.0, 0.0, 0.0, 0.0];
/// Colour of the edit cursor vertices (the high dword of `-42127453010788352`, `RebuildModel`).
pub const CURSOR_COLOR: u32 = 0xff6a_554e;

/// The class ID returned by `GetCLSID`.
pub const SIGNPOST_CLSID: u32 = 0xab72_fbb3;
/// The font the glyphs are loaded in (`740283922`).
pub const SIGN_FONT_ID: u32 = 0x2c1f_d612;
/// Glyph shade used by Draw.
pub const K_TEXT_COLOR: Vector3 =
    Vector3 { x: f32::from_bits(0x3e9e_b852), y: f32::from_bits(0x3eae_147b), z: f32::from_bits(0x3ed7_0a3d) };

/// The vertices `DrawPrims` gets, by format (eGDVertexFormat 1 = `sVF_V3F_C4`, 2 = `sVF_V3F_T2F`).
#[derive(Clone, Copy, Debug)]
pub enum PrimVertices<'a> {
    V3FC4(&'a [VertexV3FC4]),
    V3FT2F(&'a [VertexV3FT2F]),
}

impl PrimVertices<'_> {
    /// The eGDVertexFormat of the pointer the original passes.
    pub fn format(&self) -> u32 {
        match self {
            PrimVertices::V3FC4(_) => 1,
            PrimVertices::V3FT2F(_) => 2,
        }
    }
}

/// The draw-context operations Draw relies on. `DrawContext` implements this seam.
pub trait SignpostDrawContext {
    /// Sets the model transform.
    fn set_model_transform(&self, t: &Transform);
    /// Clears the texture transform for a stage.
    fn clear_tex_transform(&self, stage: i32);
    /// Applies a packed render state.
    fn set_render_state(&self, s: &PackedRenderStateBits);
    /// Resets transparency state.
    fn reset_transparency(&self);
    /// Sets the texture wrap modes for S and T on a stage.
    fn set_tex_wrap_modes(&self, s: i32, t: i32, stage: i32);
    /// Turns a texture state flag on or off for a stage.
    fn enable_texture_state_flag(&self, on: bool, stage: i32);
    /// Draws primitives; the vertex format is taken from `vertices.format()`.
    fn draw_prims(&self, prim: i32, count: u32, vertices: PrimVertices<'_>);
    /// Sets the shade colour.
    fn set_shade(&self, c: &Vector3);
    /// Resets the shade.
    fn reset_shade(&self);
    /// Sets the depth offset.
    fn set_depth_offset(&self, d: i32);
    /// Binds a texture to a stage.
    fn set_texture(&self, id: u32, stage: i32);
}

/// `sVF_V3F_T2F`: position and texture coordinates (20 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VertexV3FT2F {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub u: f32,
    pub v: f32,
}

/// A position and an ARGB colour dword (16 bytes; the bytes in memory order).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VertexV3FC4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
}

/// The view utilities `RebuildModel` reads: the zoom, the view direction's x and z components, and the viewport-to-world unit conversion. The lookup is not checked for absence.
fn view_utilities() -> Rc<dyn av_iface::ViewUtilitiesInterface> {
    ctx().view_utilities()
}

/// `SL::spMS2` of the av_iface (kept as `dyn Any`).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `SL::spRenderer` as Render3DInterface (the dyn Any slot of the av_iface).
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// The faces of the most-derived object that the methods hand out: the `OccupantInterface` face,
/// the model instance face (the virtual base) and the message target face.
pub trait SignpostVirtuals {
    /// The same object as the hooks of its PropOccupant base.
    fn prop_hooks(&self) -> &dyn crate::prop_occupant::PropOccupantVirtuals;
    fn as_occupant(&self) -> Rc<dyn OccupantInterface>;
    fn as_model_instance(&self) -> Rc<dyn ModelInstanceInterface>;
    fn as_message_target(&self) -> TargetRef;
}

/// SignpostOccupant.
pub struct SignpostOccupant {
    /// The `PropOccupant` base (its bounding box is held within it).
    pub prop: PropOccupant,
    /// The `ModelInstanceBasic` base.
    pub model: ModelInstanceBasic,
    /// The text.
    pub text: RefCell<EngineString>,
    /// Edit mode.
    pub edit_mode: Cell<bool>,
    /// The edit cursor is on (blinks every 500 ms).
    pub cursor_on: Cell<bool>,
    /// Milliseconds since the last blink.
    pub cursor_ms: Cell<u32>,
    /// The transform (its counter, flags, rotation, translation and
    /// scale).
    pub transform: RefCell<Transform>,
    /// The model's bounds.
    pub bounds: Cell<BoundingBox>,
    /// The world bounds.
    pub world_bounds: Cell<BoundingBox>,
    /// The boxes of the two faces (Pick reads them).
    pub pick_bounds: Cell<[BoundingBox; 2]>,
    /// The board, 11 quads.
    pub board: RefCell<[VertexV3FT2F; 44]>,
    /// A list of `VertexV3FT2F`, one quad per glyph.
    pub glyph_verts: RefCell<Vec<VertexV3FT2F>>,
    /// The back quad.
    pub back: RefCell<[VertexV3FC4; 4]>,
    /// The edit cursor quad.
    pub cursor: RefCell<[VertexV3FC4; 4]>,
    /// The sign textures (ids 1 to 10).
    pub textures: RefCell<[Option<Rc<TextureBindingRef>>; 10]>,
    /// A list of optional shared references to `GlyphTextureInfoInterface`, one per glyph of the text.
    pub glyphs: RefCell<Vec<Option<Rc<dyn GlyphTextureInfoInterface>>>>,
    /// The packed render state.
    pub render_state: Cell<PackedRenderStateBits>,
}

fn empty_box() -> BoundingBox {
    // The constructor's stores: min (1, 1, 1), max (0, 0, 0).
    BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } }
}

fn bbox(min: [f32; 3], max: [f32; 3]) -> BoundingBox {
    BoundingBox { min: Vector3 { x: min[0], y: min[1], z: min[2] }, max: Vector3 { x: max[0], y: max[1], z: max[2] } }
}

fn identity_transform() -> Transform {
    let mut t = Transform::default();
    t.rot.rows[0] = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
    t.rot.rows[1] = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
    t.rot.rows[2] = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t
}

impl Default for SignpostOccupant {
    fn default() -> Self {
        Self::new()
    }
}

impl SignpostOccupant {
    /// The messages a signpost listens to, in subscription order.
    const SUBSCRIPTIONS: msg::Subscriptions = msg::subscriptions![msg::ViewChanged, msg::ViewFilterChanged];

    /// Creates a sign with an empty text, edit mode and cursor off, an identity transform with scale 1 (counter 0), every box empty (min 1, max 0), and no glyph vertices, textures or glyphs.
    /// The trailing flag reset at the end of construction is dead code, since the flag was just zeroed.
    /// Methods that call the most-derived object take it as `this`.
    pub fn new() -> Self {
        Self {
            prop: PropOccupant::new(),
            model: ModelInstanceBasic::new(),
            text: RefCell::new(EngineString::default()),
            edit_mode: Cell::new(false),
            cursor_on: Cell::new(false),
            cursor_ms: Cell::new(0),
            transform: RefCell::new(identity_transform()),
            bounds: Cell::new(empty_box()),
            world_bounds: Cell::new(empty_box()),
            pick_bounds: Cell::new([empty_box(), empty_box()]),
            board: RefCell::new([VertexV3FT2F::default(); 44]),
            glyph_verts: RefCell::new(Vec::new()),
            back: RefCell::new([VertexV3FC4::default(); 4]),
            cursor: RefCell::new([VertexV3FC4::default(); 4]),
            textures: RefCell::new(Default::default()),
            glyphs: RefCell::new(Vec::new()),
            render_state: Cell::new(PackedRenderStateBits::default()),
        }
    }

    /// Adds a reference by delegating to the occupant base.
    pub fn add_ref(&self) -> u32 {
        self.prop.occ.add_ref()
    }

    /// Releases a reference by delegating to the occupant base.
    pub fn release(&self) -> u32 {
        self.prop.occ.release()
    }

    /// Releases the glyphs from the back. With non-empty text, the glyph texture manager refills them from the text, using a temporary glyph info with an empty glyph and the sign font. With empty text the already-empty vector is released again.
    /// Always returns 0, since the empty-text length is 0.
    pub fn load_textures(&self) -> u64 {
        {
            let mut g = self.glyphs.borrow_mut();
            while let Some(x) = g.pop() {
                drop(x);
            }
        }
        let len = self.text.borrow().strlen();
        if len != 0 {
            let mut info = GlyphAndFontInfo { glyph: EngineString::default(), font_id: SIGN_FONT_ID };
            let gtm = ctx().glyph_texture_manager();
            gtm.string_to_glyph_texture_array(&mut info, &mut self.text.borrow_mut(), &mut self.glyphs.borrow_mut());
            return 0;
        }
        let mut g = self.glyphs.borrow_mut();
        while let Some(x) = g.pop() {
            drop(x);
        }
        len as u64
    }

    /// Acts only when bit 0 of the model's properties differs from `b`: the occupant's flag 2 is read first, the property bit is set or cleared, the four back vertices take the back colour for `b`, and a shown sign tells the renderer to change its model (kind 5).
    /// Leaving dynamic mode while in edit mode also turns edit mode off.
    pub fn set_dynamic(&self, this: &dyn SignpostVirtuals, b: bool) {
        let props = self.model.get_properties();
        if ((props & 1).trunc::<u8>() ^ u8::from(b)) != 1 {
            return;
        }
        let shown = self.prop.occ.is_flag_set(2);
        let v = self.model.get_properties();
        self.model.set_properties(if b { v | 1 } else { v & !1 });
        let c = K_BACK_COLOR[usize::from(b)];
        for p in self.back.borrow_mut().iter_mut() {
            p.color = c;
        }
        if shown {
            let r = sl_renderer().expect("SL::spRenderer null (called through)");
            r.change_model(Some(&this.as_model_instance()), 5);
        }
        if !self.edit_mode.get() || b {
            return;
        }
        self.set_edit_mode(this, false);
    }

    /// Returns the occupant base as an occupant.
    pub fn as_occupant(&self, this: &dyn SignpostVirtuals) -> Rc<dyn OccupantInterface> {
        this.as_occupant()
    }

    /// Copies the text into `out`.
    pub fn get_text(&self, out: &mut EngineString) {
        out.copy_from(&self.text.borrow());
    }

    /// Returns the owning occupant (the occupant base).
    pub fn get_owner(&self, this: &dyn SignpostVirtuals) -> Rc<dyn OccupantInterface> {
        this.as_occupant()
    }

    /// Setting the owner does nothing.
    pub fn set_owner(&self, _owner: Option<&Rc<dyn av_iface::Object>>) {}

    /// Gets the local bounding box.
    pub fn get_bounds(&self, out: &mut BoundingBox) {
        *out = self.bounds.get();
    }

    /// Gets the world bounding box.
    pub fn get_world_bounds(&self, out: &mut BoundingBox) {
        *out = self.world_bounds.get();
    }

    /// Copies the transform out.
    pub fn get_transform(&self, out: &mut Transform) {
        out.assign(&self.transform.borrow());
    }

    /// Sets the transform.
    pub fn set_transform(&self, t: &Transform) {
        self.transform.borrow_mut().assign(t);
    }

    /// The sort value is always 0.
    pub fn get_sort_value(&self, out: &mut u32) {
        *out = 0;
    }

    /// Returns the class ID `0xab72fbb3`.
    pub fn get_gz_clsid(&self) -> u32 {
        SIGNPOST_CLSID
    }

    /// Tests the ray (origin and direction) against the two face boxes in turn; a hit no farther than `dist` replaces it and picks the sign. A farther hit on face 0 still tries face 1.
    /// The pick context's fields are passed in as arguments.
    pub fn pick(&self, origin: &[f32; 3], dir: &[f32; 3], dist: &mut f32) -> bool {
        use crate::geometry_utilities::GeometryUtilities as G;
        for b in self.pick_bounds.get() {
            let mn = [b.min.x, b.min.y, b.min.z];
            let mx = [b.max.x, b.max.y, b.max.z];
            let mut hit = [0f32; 3];
            if G::ray_intersects_bounding_box(origin, dir, &mn, &mx, Some(&mut hit)) {
                let d = G::length_of_line(origin, &hit);
                if *dist >= d {
                    *dist = d;
                    return true;
                }
            }
        }
        false
    }

    /// Does nothing before Init. Otherwise it sets the transform and render state, draws the untextured back quad, then the glyph quads textured with each glyph's binding, shaded with the text colour at depth offset 1.
    /// It draws the cursor quad untextured when edit mode and the blink are on, then the board quads 1..=10 with the sign textures.
    /// The glyph count is the byte span divided by 8, truncated to int. Returns true.
    pub fn draw(&self, ctx: &dyn SignpostDrawContext, _force: bool) -> bool {
        if !self.prop.occ.is_initialized() {
            return true;
        }
        ctx.set_model_transform(&self.transform.borrow());
        ctx.clear_tex_transform(0);
        ctx.set_render_state(&self.render_state.get());
        ctx.reset_transparency();
        ctx.set_tex_wrap_modes(2, 2, 0);
        ctx.enable_texture_state_flag(false, 0);
        ctx.draw_prims(6, 4, PrimVertices::V3FC4(&self.back.borrow()[..]));
        ctx.enable_texture_state_flag(true, 0);
        ctx.set_shade(&K_TEXT_COLOR);
        let glyphs = self.glyphs.borrow().clone();
        let n = glyphs.len().trunc::<i32>();
        ctx.set_depth_offset(1);
        for i in 0..n.max(0).wrap::<usize>() {
            let b = glyphs[i]
                .as_ref()
                .expect("null glyph (called through)")
                .get_texture_binding()
                .expect("glyph without binding (called through)");
            ctx.set_texture(crate::lot_retaining_wall_model::binding_first_id(&b), 0);
            let gv = self.glyph_verts.borrow();
            ctx.draw_prims(6, 4, PrimVertices::V3FT2F(&gv[i * 4..i * 4 + 4]));
        }
        ctx.reset_shade();
        if self.edit_mode.get() && self.cursor_on.get() {
            ctx.enable_texture_state_flag(false, 0);
            ctx.draw_prims(6, 4, PrimVertices::V3FC4(&self.cursor.borrow()[..]));
            ctx.enable_texture_state_flag(true, 0);
        }
        for i in 0..10 {
            let b = self.textures.borrow()[i].clone().expect("sign texture null (called through)");
            ctx.set_texture(crate::lot_retaining_wall_model::binding_first_id(&b), 0);
            let q = (i + 1) * 4;
            ctx.draw_prims(6, 4, PrimVertices::V3FT2F(&self.board.borrow()[q..q + 4]));
        }
        ctx.set_depth_offset(0);
        true
    }

    /// Lays out the board, glyph quads, back and cursor in viewport units scaled by zoom, turns the transform to face the camera (atan2 of the view direction), recomputes the boxes, and moves the occupant (manager, bit 0) and the model (renderer, bit 1). Returns 0.
    pub fn rebuild_model(&self, this: &dyn SignpostVirtuals) -> u64 {
        let glyphs = self.glyphs.borrow().clone();
        let count = glyphs.len().trunc::<i32>();
        // Sum of the glyph widths, max of the heights (unsigned, `cmova`).
        let (mut wsum, mut hmax) = (0i32, 0u32);
        for (i, g) in glyphs.iter().enumerate() {
            let (w, h) = g.as_ref().expect("null glyph (called through)").get_glyph_size();
            if i == 0 {
                wsum = w;
                hmax = h.cast_unsigned();
            } else {
                wsum = wsum.wrapping_add(w);
                if h.cast_unsigned() > hmax {
                    hmax = h.cast_unsigned();
                }
            }
        }
        let (row_w, row_h): (i32, u32) = if self.edit_mode.get() {
            (wsum.wrapping_add(4), if hmax != 0 { hmax } else { 24 })
        } else if wsum == 0 {
            (1, 24)
        } else {
            (wsum, hmax)
        };
        let vu = view_utilities();
        let zoom_scale = K_SCALE_BY_ZOOM[vu.zoom().wrap::<usize>()];
        let board_w = vu.viewport_units_to_world_units(row_w.to_f32_lossy()) * zoom_scale;
        let board_h = vu.viewport_units_to_world_units(row_h.cast_signed().to_f32_lossy()) * zoom_scale;
        let half_w = board_w * 0.5f32;
        let margin = vu.viewport_units_to_world_units(8.0) * zoom_scale;
        let tab_w = vu.viewport_units_to_world_units(64.0) * zoom_scale;
        let pad = vu.viewport_units_to_world_units(8.0) * zoom_scale;
        let half_pad = 0.5f32 * pad;
        let top = margin + margin + tab_w + board_h + pad;
        let top_y = top - margin;
        let mid_y = top_y - board_h;
        let bot_y = mid_y - margin;
        let left_off = half_w + margin;
        let mut left_x = margin - left_off;
        let neg_off = -left_off;
        let right_x = board_w + left_x;
        let inner_right = margin + right_x;
        let inner_left = bot_y - tab_w;
        let bottom = inner_left - pad;
        let neg_half_pad = -half_pad;
        // Model properties; bit 0 selects the back colour.
        let color = K_BACK_COLOR[(self.model.get_properties() & 1).wrap::<usize>()];
        {
            let c = |x, y| VertexV3FC4 { x, y, z: 0.0, color };
            *self.back.borrow_mut() = [c(left_x, top_y), c(left_x, mid_y), c(right_x, mid_y), c(right_x, top_y)];
        }
        {
            // The 44 board vertices as the stores leave them (the eight late
            // u fix-ups of quads 7 and 8 included).
            let p = |x, y, u, v| VertexV3FT2F { x, y, z: 0.0, u, v };
            *self.board.borrow_mut() = [
                p(left_x, top_y, 0.0, 0.0),
                p(left_x, mid_y, 0.0, 1.0),
                p(right_x, mid_y, 1.0, 1.0),
                p(right_x, top_y, 1.0, 0.0),
                p(neg_off, top, 0.0, 0.0),
                p(neg_off, top_y, 0.0, 1.0),
                p(left_x, top_y, 1.0, 1.0),
                p(left_x, top, 1.0, 0.0),
                p(right_x, top, 0.0, 0.0),
                p(right_x, top_y, 0.0, 1.0),
                p(inner_right, top_y, 1.0, 1.0),
                p(inner_right, top, 1.0, 0.0),
                p(neg_off, mid_y, 0.0, 0.0),
                p(neg_off, bot_y, 0.0, 1.0),
                p(left_x, bot_y, 1.0, 1.0),
                p(left_x, mid_y, 1.0, 0.0),
                p(right_x, mid_y, 0.0, 0.0),
                p(right_x, bot_y, 0.0, 1.0),
                p(inner_right, bot_y, 1.0, 1.0),
                p(inner_right, mid_y, 1.0, 0.0),
                p(left_x, top, 0.0, 0.0),
                p(left_x, top_y, 0.0, 1.0),
                p(right_x, top_y, 1.0, 1.0),
                p(right_x, top, 1.0, 0.0),
                p(left_x, mid_y, 0.0, 0.0),
                p(left_x, bot_y, 0.0, 1.0),
                p(right_x, bot_y, 1.0, 1.0),
                p(right_x, mid_y, 1.0, 0.0),
                p(neg_off, top_y, 1.0, 0.0),
                p(neg_off, mid_y, 0.0, 0.0),
                p(left_x, mid_y, 0.0, 1.0),
                p(left_x, top_y, 1.0, 1.0),
                p(right_x, top_y, 1.0, 0.0),
                p(right_x, mid_y, 0.0, 0.0),
                p(inner_right, mid_y, 0.0, 1.0),
                p(inner_right, top_y, 1.0, 1.0),
                p(neg_half_pad, bot_y, 0.0, 0.0),
                p(neg_half_pad, inner_left, 0.0, 1.0),
                p(half_pad, inner_left, 1.0, 1.0),
                p(half_pad, bot_y, 1.0, 0.0),
                p(neg_half_pad, inner_left, 0.0, 0.0),
                p(neg_half_pad, bottom, 0.0, 1.0),
                p(half_pad, bottom, 1.0, 1.0),
                p(half_pad, inner_left, 1.0, 0.0),
            ];
        }
        self.glyph_verts.borrow_mut().resize(glyphs.len() * 4, VertexV3FT2F::default());
        let mut ring_idx;
        if count > 0 {
            let mut i = 0usize;
            loop {
                let g = glyphs[i].as_ref().expect("null glyph (called through)");
                let mut r = GridRect::<f32>::default();
                g.get_glyph_texture_coordinates(&mut r);
                let (w, _) = g.get_glyph_size();
                let rot_cos = vu.viewport_units_to_world_units(w.to_f32_lossy()) * zoom_scale;
                let rot_sin = rot_cos + left_x;
                ring_idx = rot_sin;
                let mut gv = self.glyph_verts.borrow_mut();
                gv[i * 4] = VertexV3FT2F { x: left_x, y: top_y, z: 0.0, u: r.x1, v: r.y1 };
                gv[i * 4 + 1] = VertexV3FT2F { x: left_x, y: mid_y, z: 0.0, u: r.x1, v: r.y2 };
                gv[i * 4 + 2] = VertexV3FT2F { x: ring_idx, y: mid_y, z: 0.0, u: r.x2, v: r.y2 };
                gv[i * 4 + 3] = VertexV3FT2F { x: ring_idx, y: top_y, z: 0.0, u: r.x2, v: r.y1 };
                i += 1;
                if count.wrap::<usize>() == i {
                    break;
                }
                left_x = rot_sin;
            }
        } else {
            ring_idx = left_x;
        }
        if self.edit_mode.get() {
            let quad_x = vu.viewport_units_to_world_units(2.0);
            let quad_y = ring_idx + quad_x;
            let quad_z = vu.viewport_units_to_world_units(2.0);
            let quad_w = zoom_scale * quad_z + quad_x + ring_idx;
            let color = CURSOR_COLOR.to_le_bytes();
            let c = |x, y| VertexV3FC4 { x, y, z: 0.0, color };
            *self.cursor.borrow_mut() = [c(quad_y, top_y), c(quad_y, mid_y), c(quad_w, mid_y), c(quad_w, top_y)];
        }
        let mut t = self.transform.borrow_mut();
        if t.trans_scale[3] != 1.0 {
            t.trans_scale[3] = 1.0;
            t.flags &= 0xfd;
            t.generation = t.generation.wrapping_add(1);
        }
        if t.flags & 4 != 0 {
            t.rot.rows[0] = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
            t.rot.rows[1] = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
            t.rot.rows[2] = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
            t.flags &= 0xfb;
            t.generation = t.generation.wrapping_add(1);
        }
        let [r0, r1, r2] = t.rot.rows;
        let (m00, m01, m02) = (r0.x, r0.y, r0.z);
        let (m10, m11, m12) = (r1.x, r1.y, r1.z);
        let (m20, m21, m22) = (r2.x, r2.y, r2.z);
        // Angle comes from the crate's x86 libm `atan2f`, as the pylon occupant uses.
        let ang = framework::x86_libm::atan2f(-vu.view_dir()[0], -vu.view_dir()[2]);
        let (s, c) = framework::x86_libm::sincosf(ang);
        let face_u = c * m00 - s * m02;
        let face_v = c * m10 - s * m12;
        let face_n = c * m20 - s * m22;
        let glyph_i = m02 * c + m00 * s;
        let glyph_x = m12 * c + m10 * s;
        let glyph_y = c * m22 + s * m20;
        let glyph_w = m11 * bot_y;
        let glyph_h = m21 * bot_y;
        let glyph_u = m01 * bot_y;
        let glyph_v = m01 * bottom;
        t.rot.rows[0].x = face_u;
        t.rot.rows[1].x = face_v;
        t.rot.rows[2].x = face_n;
        t.rot.rows[0].z = glyph_i;
        t.rot.rows[1].z = glyph_x;
        t.rot.rows[2].z = glyph_y;
        let glyph_n = glyph_i * 0.0f32;
        let glyph_q = glyph_x * 0.0f32;
        let edge_a = glyph_y * 0.0f32;
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(1);
        self.bounds.set(bbox([neg_off, bottom, 0.0], [inner_right, top, 0.0]));
        let edge_b = bottom * m11;
        let edge_c = bottom * m21;
        let edge_d = m01 * top;
        let edge_e = m11 * top;
        let edge_f = top * m21;
        let edge_g = neg_off * face_v;
        let edge_h = neg_off * face_n;
        let edge_i = neg_off * face_u;
        let edge_j = neg_half_pad * face_u;
        let edge_k = inner_right * face_v;
        let edge_l = inner_right * face_n;
        let edge_m = half_pad * face_u;
        let edge_n = inner_right * face_u;
        let (tx, ty, tz) = (t.trans_scale[0], t.trans_scale[1], t.trans_scale[2]);
        drop(t);
        let edge_o = glyph_v + edge_i + glyph_n + tx;
        let edge_p = edge_e + edge_k;
        let edge_q = edge_f + edge_l;
        let edge_r = glyph_u + edge_m;
        let edge_s = edge_d + edge_n;
        let cell_a = edge_g + edge_b + glyph_q;
        let cell_b = edge_h + edge_c + edge_a;
        let cell_c = cell_a + ty;
        let cell_d = cell_b + tz;
        let cell_e = edge_q + edge_a;
        let cell_f = edge_r + glyph_n;
        let cell_g = edge_s + glyph_n;
        let cell_h = edge_p + glyph_q + ty;
        let cell_i = cell_e + tz;
        let cell_j = cell_f + tx;
        let cell_k = cell_g + tx;
        let lt = |a: f32, b: f32| if a < b { a } else { b };
        let gt = |a: f32, b: f32| if a > b { a } else { b };
        let wmin = [lt(edge_o, cell_k), lt(cell_c, cell_h), lt(cell_d, cell_i)];
        let wmax = [gt(edge_o, cell_k), gt(cell_c, cell_h), gt(cell_d, cell_i)];
        self.world_bounds.set(bbox(wmin, wmax));
        self.prop.bbox_min.set(wmin);
        self.prop.bbox_max.set(wmax);
        let arm_a = edge_g + glyph_w;
        let arm_b = edge_i + glyph_u;
        let arm_c = edge_j + glyph_v;
        let arm_d = edge_h + glyph_h + edge_a;
        let arm_e = arm_b + glyph_n;
        let arm_f = arm_c + glyph_n;
        let arm_g = arm_a + glyph_q + ty;
        let arm_h = arm_d + tz;
        let arm_i = arm_e + tx;
        let arm_j = arm_f + tx;
        let face0 = bbox(
            [lt(arm_i, cell_k), lt(arm_g, cell_h), lt(arm_h, cell_i)],
            [gt(arm_i, cell_k), gt(arm_g, cell_h), gt(arm_h, cell_i)],
        );
        let mesh_a = face_v * neg_half_pad;
        let mesh_b = glyph_w + face_v * half_pad;
        let mesh_c = glyph_q + (edge_b + mesh_a);
        let mesh_d = glyph_q + mesh_b;
        let mesh_e = face_n * half_pad;
        let mesh_f = edge_c + face_n * neg_half_pad;
        let mesh_g = glyph_h + mesh_e;
        let mesh_h = edge_a + mesh_f;
        let mesh_i = edge_a + mesh_g;
        let mesh_j = ty + mesh_c;
        let mesh_k = ty + mesh_d;
        let mesh_l = tz + mesh_h;
        let mesh_m = tz + mesh_i;
        let face1 = bbox(
            [if cell_j > arm_j { arm_j } else { cell_j }, lt(mesh_j, mesh_k), lt(mesh_l, mesh_m)],
            [gt(arm_j, cell_j), gt(mesh_j, mesh_k), gt(mesh_l, mesh_m)],
        );
        self.pick_bounds.set([face0, face1]);
        // Checks flag 1 with `is_flag_set`; if it is set, asks the occupant manager to
        // `move_occupant` with `false`.
        if self.prop.occ.is_flag_set(1) {
            let om = ctx().occupant_manager();
            om.move_occupant(Some(&this.as_occupant()), false);
        }
        if !self.prop.occ.is_flag_set(2) {
            return 0;
        }
        let r = sl_renderer().expect("SL::spRenderer null (called through)");
        let mi = this.as_model_instance();
        r.move_model(Some(&mi));
        r.change_model(Some(&mi), 3);
        0
    }

    /// Initialises the sign once and returns true if it is already initialised. A sign not loaded by Read (flag bit 1 clear) gets unit boxes, prop type 0xab72fbb3 and flag 0x10. Then it initialises the prop and the render state, loads the ten sign textures from the factory (releasing each old one), subscribes to the two spMS2 notifications, loads textures and rebuilds the model. Returns true.
    pub fn init(&self, this: &dyn SignpostVirtuals) -> bool {
        let occ = this.as_occupant();
        if occ.is_initialized() {
            return true;
        }
        if self.prop.occ.state_byte() & 2 == 0 {
            self.bounds.set(bbox([0.0; 3], [1.0; 3]));
            self.world_bounds.set(bbox([0.0; 3], [1.0; 3]));
            self.prop.bbox_max.set([1.0; 3]);
            self.prop.set_prop_type(SIGNPOST_PROP_TYPE);
            occ.set_flag(16);
        }
        self.prop.init(&*occ);
        let mut rs = self.render_state.get();
        rs.pack_render_state(true, true, true, false, true, 1, false, 3, 4, 5, -1, -1.0, 1, -1);
        self.render_state.set(rs);
        let factory = ctx().try_texture_binding_factory();
        for i in 0..10 {
            let key = PersistResourceKey {
                type_id: SIGN_TEXTURE_TYPE,
                group_id: SIGN_TEXTURE_GROUP,
                instance_id: K_SIGN_TEXTURE_ID[i + 1],
            };
            drop(self.textures.borrow_mut()[i].take());
            let slot =
                factory.as_ref().expect("SL::spTextureBindingFactory null (called through)").get_binding_by_key(&key);
            self.textures.borrow_mut()[i] = slot;
        }
        let ms2 = sl_ms2().expect("SL::spMS2 null (called through)");
        let target = this.as_message_target();
        Self::SUBSCRIPTIONS.add(&*ms2, &target);
        self.load_textures();
        self.rebuild_model(this);
        true
    }

    /// Returns true if not initialised. Otherwise it turns off the two notifications, releases the textures and the glyphs (glyphs from the back), removes the edit mode's tick target, shuts down the prop and returns true.
    pub fn shutdown(&self, this: &dyn SignpostVirtuals) -> bool {
        let occ = this.as_occupant();
        if !occ.is_initialized() {
            return true;
        }
        let ms2 = sl_ms2().expect("SL::spMS2 null (called through)");
        let target = this.as_message_target();
        Self::SUBSCRIPTIONS.remove(&*ms2, &target);
        for i in 0..10 {
            let t = self.textures.borrow_mut()[i].take();
            drop(t);
        }
        {
            let mut g = self.glyphs.borrow_mut();
            while let Some(x) = g.pop() {
                drop(x);
            }
        }
        if self.edit_mode.get() {
            atm_remove_tick_target(&target, 128);
        }
        self.prop.shutdown(&*occ);
        true
    }

    /// Each tick adds the message's elapsed time divided by 1000 to the timer and flips the cursor every 500. Message 0xa6b79602 rebuilds the model. Message 0x6cdb65b sets flag bit 1 when the message's filter includes this occupant and spPropDeveloper shows signs, otherwise it clears the bit. Then the prop's `DoMessage` runs.
    pub fn do_message(&self, this: &dyn SignpostVirtuals, msg: &dyn Message2) -> bool {
        msg::match_msg!(msg {
            msg::AnimationTick(_) => {
                let v = ((msg.get_data(2) / 1000).trunc::<u32>()).wrapping_add(self.cursor_ms.get());
                self.cursor_ms.set(v);
                if v >= 500 {
                    self.cursor_on.set(!self.cursor_on.get());
                    self.cursor_ms.set(0);
                }
            }
            msg::ViewChanged(_) => {
                self.rebuild_model(this);
            }
            msg::ViewFilterChanged(_) => {
                let occ = this.as_occupant();
                let included = message_filter_includes(msg, &occ);
                self.apply_visibility(&*occ, included);
            }
            _ => {}
        });
        self.prop.do_message(this.prop_hooks(), msg)
    }

    /// Once the filter has answered, sets flag 2 on this occupant if included, otherwise clears it.
    pub fn apply_visibility(&self, occ: &dyn OccupantInterface, included: bool) {
        let shown = included && ctx().prop_developer().are_signs_and_labels_visible();
        if shown {
            if !occ.is_flag_set(2) {
                occ.set_flag(2);
            }
        } else if occ.is_flag_set(2) {
            occ.clear_flag(2);
        }
    }

    /// Turning bit 1 on is refused while spPropDeveloper hides signs. When bit 1 changes, the model is inserted into or removed from the renderer as needed. Then the base `set_all_flags` runs.
    pub fn set_all_flags(&self, this: &dyn SignpostVirtuals, mut f: u32) {
        let cur = self.prop.occ.get_flags().trunc::<u8>();
        let mut changed = cur ^ (f.trunc::<u8>());
        if (f.trunc::<u8>() & changed) & 2 != 0 {
            let pd = ctx().prop_developer();
            if !pd.are_signs_and_labels_visible() {
                f &= 0xffff_fffd;
                changed = cur ^ (f.trunc::<u8>());
            }
        }
        if changed & 2 != 0 {
            let r = sl_renderer().expect("SL::spRenderer null (called through)");
            let mi = this.as_model_instance();
            let inserted = r.is_model_inserted(Some(&mi));
            if f.trunc::<u8>() & 2 == 0 {
                if inserted {
                    r.remove_model(Some(&mi));
                }
            } else if !inserted {
                r.insert_model(Some(&mi));
            }
        }
        self.prop.occ.set_all_flags(f);
    }

    /// Setting the same non-empty text (case-sensitive comparison) does nothing. Otherwise it stores the text, reloads the textures and rebuilds the model.
    pub fn set_text(&self, this: &dyn SignpostVirtuals, s: &EngineString) {
        {
            let t = self.text.borrow();
            if t.compare_to(s, true) == std::cmp::Ordering::Equal && t.strlen() != 0 {
                return;
            }
        }
        self.text.borrow_mut().copy_from(s);
        self.load_textures();
        self.rebuild_model(this);
    }

    /// Moves the three world boxes by the change in translation and stores the new translation (updating flag bit 0 and the counter). Then the prop's `SetPosition` runs and, if bit 1 is set, the renderer changes the model with mode 4.
    pub fn set_position(&self, this: &dyn SignpostVirtuals, p: &[f32; 3]) -> u64 {
        let mut t = self.transform.borrow_mut();
        let dx = p[0] - t.trans_scale[0];
        let dy = p[1] - t.trans_scale[1];
        let dz = p[2] - t.trans_scale[2];
        let mv = |b: BoundingBox| {
            bbox([b.min.x + dx, b.min.y + dy, b.min.z + dz], [b.max.x + dx, b.max.y + dy, b.max.z + dz])
        };
        self.world_bounds.set(mv(self.world_bounds.get()));
        let [a, b] = self.pick_bounds.get();
        self.pick_bounds.set([mv(a), mv(b)]);
        t.trans_scale[0] = p[0];
        t.trans_scale[1] = p[1];
        t.trans_scale[2] = p[2];
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
        drop(t);
        self.prop.set_position(p);
        if !self.prop.occ.is_flag_set(2) {
            return 0;
        }
        let r = sl_renderer().expect("SL::spRenderer null (called through)");
        r.change_model(Some(&this.as_model_instance()), 4);
        0
    }

    /// On a change of mode: turning off removes the tick target and disables dynamic; turning on enables dynamic, adds the tick target and shows the cursor. Then the model is rebuilt.
    pub fn set_edit_mode(&self, this: &dyn SignpostVirtuals, on: bool) {
        if self.edit_mode.get() == on {
            return;
        }
        self.edit_mode.set(on);
        if on {
            self.set_dynamic(this, true);
            atm_add_tick_target(&this.as_message_target(), 128);
            self.cursor_ms.set(0);
            self.cursor_on.set(true);
        } else {
            atm_remove_tick_target(&this.as_message_target(), 128);
            self.set_dynamic(this, false);
        }
        self.rebuild_model(this);
    }

    /// Writes version 2, then the prop, the text and the translation. Returns whether the stream has no error.
    pub fn write(&self, this: &dyn SignpostVirtuals, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        let occ = this.as_occupant();
        if self.prop.write(&*occ, s) {
            s.set_gz_str(&self.text.borrow());
            let t = self.transform.borrow().trans_scale;
            s.set_float32(t[0]);
            s.set_float32(t[1]);
            s.set_float32(t[2]);
        }
        !s.get_error()
    }

    /// Reads the version, the prop, the text, a discarded dword in version 1, and the translation (zeroing each float first), then flags bit 0 and the counter. Returns whether the stream has no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if self.prop.read(s) {
            s.get_gz_str(&mut self.text.borrow_mut());
            if ver == 1 {
                let mut dropped = 0u32;
                s.get_uint32(&mut dropped);
            }
            let (mut x, mut y, mut z) = (0f32, 0f32, 0f32);
            s.get_float32(&mut x);
            s.get_float32(&mut y);
            s.get_float32(&mut z);
            let mut t = self.transform.borrow_mut();
            t.trans_scale[0] = x;
            t.trans_scale[1] = y;
            t.trans_scale[2] = z;
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
        }
        !s.get_error()
    }
}

/// Frees the glyphs, the textures (last to first), the glyph vertices and the text, then drops the model instance and occupant bases in that order.
impl Drop for SignpostOccupant {
    fn drop(&mut self) {
        self.glyphs.get_mut().clear();
        let tex = self.textures.get_mut();
        for i in (0..10).rev() {
            tex[i] = None;
        }
    }
}

/// The filter comes from the message's payload, which is the sender's view-filter info;
/// its first field is the occupant filter, asked whether it includes this occupant.
/// Unlike the original game, the view-filter info has no port, so the `dyn Any` it is
/// must hold the filter as an `Rc<dyn OccupantFilterInterface>`. A null pointer or filter
/// crashes here too.
fn message_filter_includes(msg: &dyn Message2, occ: &Rc<dyn OccupantInterface>) -> bool {
    let p = msg.get_data(2) as *const Option<Rc<ViewFilterInformation>>;
    assert!(!p.is_null(), "GetVoid2 null, the original dereferences it");
    // SAFETY: the sender keeps the Option alive during the MessageSend (view3_d_win.rs).
    let info = unsafe { (*p).clone() }.expect("null cSC4ViewFilterInformation filter");
    let filter = info.clone();
    filter.is_occupant_included(Some(occ))
}

/// Returns the animation tick manager held globally; no null check is made.
fn sl_atm() -> Rc<dyn AnimationTickManagerInterface> {
    crate::sl_accessor::atm_typed().expect("SL::ATM() null: the original calls through it unchecked")
}

/// Registers the target with the animation tick manager for the given mask.
fn atm_add_tick_target(target: &TargetRef, mask: u32) {
    sl_atm().add_tickable_object(Some(target), mask);
}

/// Unregisters the target from the animation tick manager for the given mask.
fn atm_remove_tick_target(target: &TargetRef, mask: u32) {
    sl_atm().remove_tickable_object(Some(target), mask);
}

// ---- P-tools-2: the sign as a COM object ----

/// The sign as a COM object, exposing the interface faces: `SignpostOccupantInterface`,
/// `PropOccupantInterface`, `MessageTarget2Interface`, `OccupantInterface`, `Serializable` and the
/// model instance. Unlike the original game, one Rc answers every face.
pub struct SignpostOccupantObject {
    me: Weak<SignpostOccupantObject>,
    pub sign: SignpostOccupant,
}

impl SignpostOccupantObject {
    /// Creates a new sign via [`SignpostOccupant::new`]; the object passes itself as the hooks of the sign and of its prop occupant.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), sign: SignpostOccupant::new() })
    }

    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4SignpostOccupant outside its Rc")
    }
}

impl SignpostVirtuals for SignpostOccupantObject {
    fn prop_hooks(&self) -> &dyn crate::prop_occupant::PropOccupantVirtuals {
        self
    }
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me() as Rc<dyn OccupantInterface>
    }
    fn as_model_instance(&self) -> Rc<dyn ModelInstanceInterface> {
        self.me() as Rc<dyn ModelInstanceInterface>
    }
    fn as_message_target(&self) -> TargetRef {
        self.me() as TargetRef
    }
}

impl crate::prop_occupant::PropOccupantVirtuals for SignpostOccupantObject {
    framework::delegate! { to self.sign.prop.occ;
        fn is_initialized(&self) -> bool;
        fn get_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>>;
    }
    fn has_property(&self, id: u32) -> bool {
        av_iface::PropertyHolderInterface::has_property(&**self.sign.prop.occ.holder(), id)
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.me() as Rc<dyn OccupantInterface>)
    }
    fn as_prop_face(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
        Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
    }
    framework::delegate! { to self.sign.prop;
        fn get_prop_timer_state(&self, mask: av_iface::PropOccupantPropTimerMask) -> bool;
    }
    framework::delegate! { to self.sign.prop, hooks self;
        fn set_state(&self, state: u32);
        fn set_prop_timer_state(&self, mask: av_iface::PropOccupantPropTimerMask, on: bool);
    }
}

impl framework::message2::MessageTarget2Interface for SignpostOccupantObject {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// Message-target entry point, forwarding to the sign's `DoMessage`.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.sign.do_message(self, &**msg)
    }
}

impl av_iface::Object for SignpostOccupantObject {
    // Message ID 0x4b44fbe2 returns this; any other interface is passed to the prop occupant's the interface lookup.
    framework::interfaces! { SignpostOccupantObject {
        dyn av_iface::SignpostOccupantInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::PropOccupantInterface,
        id crate::prop_occupant::IID_PROP_OCCUPANT_E9793A65 => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn av_iface::Serializable,
        dyn av_iface::OccupantInterface,
        dyn av_iface::Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.sign.prop.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.sign.prop.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.sign.add_ref(),
            framework::refcount::Op::Release => self.sign.release(),
            framework::refcount::Op::Get => self.sign.prop.occ.ref_count(),
        }
    }
}

// The `PropOccupantInterface` face: the sign overrides none of its methods.
crate::isc4_prop_occupant_face!(SignpostOccupantObject, sign.prop, sign.prop);

/// The `Serializable` face.
impl av_iface::Serializable for SignpostOccupantObject {
    framework::delegate! { to self.sign, hooks self;
        fn write(&self, s: &dyn OStream) -> bool;
    }
    framework::delegate! { to self.sign;
        fn read(&self, s: &dyn IStream) -> bool;
    }
    fn get_gzclsid(&self) -> u32 {
        self.sign.get_gz_clsid()
    }
}

/// The `SignpostOccupantInterface` face of the object.
impl av_iface::SignpostOccupantInterface for SignpostOccupantObject {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.sign.as_occupant(self))
    }
    framework::delegate! { to self.sign;
        fn get_text(&self, out_string: &mut EngineString);
    }
    framework::delegate! { to self.sign, hooks self;
        fn set_text(&self, text: &mut EngineString);
        fn set_dynamic(&self, dynamic: bool);
        fn set_edit_mode(&self, edit_mode: bool);
    }
}

/// The av_scene3d `DrawContext` (what Render3D hands out) as [`SignpostDrawContext`]: each
/// method is the `DrawContext` function the trait names.
pub struct S3dSignDraw<'a>(pub &'a av_scene3d::draw_context::DrawContext);

impl SignpostDrawContext for S3dSignDraw<'_> {
    framework::delegate! { to self.0;
        fn set_model_transform(&self, t: &Transform);
        fn clear_tex_transform(&self, stage: i32);
        fn set_render_state(&self, s: &PackedRenderStateBits);
        fn reset_transparency(&self);
        fn set_tex_wrap_modes(&self, s: i32, t: i32, stage: i32);
        fn enable_texture_state_flag(&self, on: bool, stage: i32);
    }
    fn draw_prims(&self, prim: i32, count: u32, vertices: PrimVertices<'_>) {
        let fmt = vertices.format();
        let p = match vertices {
            PrimVertices::V3FC4(v) => {
                assert!(v.len() >= count as usize);
                v.as_ptr().cast::<u8>()
            }
            PrimVertices::V3FT2F(v) => {
                assert!(v.len() >= count as usize);
                v.as_ptr().cast::<u8>()
            }
        };
        // SAFETY: `count` repr(C) vertices of the format's size (16 B sVF_V3F_C4, 20 B sVF_V3F_T2F).
        unsafe { self.0.draw_prims_buffer(prim.cast_unsigned(), fmt, count, p) }
    }
    framework::delegate! { to self.0;
        fn set_shade(&self, c: &Vector3);
        fn reset_shade(&self);
        fn set_depth_offset(&self, d: i32);
    }
    fn set_texture(&self, id: u32, stage: i32) {
        self.0.set_texture(id.cast_signed(), stage);
    }
}

/// The model-instance face: the sign's own overrides, and the base model instance's for the rest.
impl ModelInstanceInterface for SignpostOccupantObject {
    /// Returns the stored owner.
    fn get_owner(&self) -> Option<Rc<dyn av_iface::Object>> {
        Some(av_iface::occupant_handle(self.me()))
    }
    /// Setting the owner does nothing.
    fn set_owner(&self, owner: Option<&Rc<dyn av_iface::Object>>) {
        self.sign.set_owner(owner);
    }
    framework::delegate! { to self.sign.model;
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, custom_data: *mut std::ffi::c_void);
    }
    framework::delegate! { to self.sign;
        fn get_bounds(&self, out_bounding_box: &mut BoundingBox);
        fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox);
        fn get_transform(&self, out_transform: &mut Transform);
        /// Forwards to the sign's transform setter.
        fn set_transform(&self, transform: &Transform);
    }
    /// Forwards to the shared pick routine, which uses the pick ray and the best hit distance held in the pick context.
    fn pick(&self, pick_context: &mut av_iface::PickContext) -> bool {
        self.sign.pick(&pick_context.origin, &pick_context.dir, &mut pick_context.dist)
    }
    /// Forwards to the shared draw routine, using the context's [`SignpostDrawContext`] view.
    fn draw(&self, draw_context: &av_iface::DrawContext, draw_flag: bool) -> bool {
        self.sign.draw(&S3dSignDraw(draw_context), draw_flag)
    }
    framework::delegate! { to self.sign.model;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords) {
        let a = *out_draw_attributes;
        self.sign.model.set_draw_attributes(&a);
    }
    /// Forwards to the sort-value routine.
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        self.sign.get_sort_value(out_sort_value);
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        self.sign.model.get_res_model()
    }
}

/// Implements the occupant interface for the sign: init, shutdown, position and flag setters, then the position, bounding-box and lot-tag accessors from the prop occupant, then the base occupant methods.
impl OccupantInterface for SignpostOccupantObject {
    fn as_signpost_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::SignpostOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::SignpostOccupantInterface>)
    }
    fn as_prop_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::PropOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::PropOccupantInterface>)
    }
    /// The interface lookup (this, Occupant) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn self_occupant(&self) -> Option<std::rc::Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn OccupantInterface>)
    }
    framework::delegate! { to self.sign, hooks self;
        /// Forwards to the sign's initialisation.
        fn init(&self) -> bool;
        /// Forwards to the sign's shutdown.
        fn shutdown(&self) -> bool;
    }
    framework::delegate! { to self.sign.prop.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn av_iface::PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.sign.prop.get_position(out_position);
    }
    /// Forwards to the position setter.
    fn set_position(&self, vector: &[f32; 3]) {
        self.sign.set_position(self, vector);
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        self.sign.prop.get_bounding_box(out_min, out_max);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        self.sign.prop.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.sign.prop.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, removal_flags: i32);
        fn can_remove(&self, remove: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.sign.prop.occ.post_occupant_message(self, msg_type, msg_data);
    }
    fn get_highlight(&self) -> i32 {
        self.sign.prop.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
        self.sign.prop.occ.set_highlight(self, highlight, highlight_flag);
    }
    fn set_visibility(&self, visible: bool, visible_flag: bool) {
        self.sign.prop.occ.set_visibility(self, visible, visible_flag);
    }
    framework::delegate! { to self.sign.prop.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn av_iface::PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.sign.prop.occ, hooks self;
        fn is_occupant_group(&self, occupant_group: u32) -> bool;
        fn add_occupant_group(&self, group: u32);
        fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.sign.prop.occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, box_values: &[u8; 4]);
    }
    framework::delegate! { to self.sign.prop;
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.sign.prop.occ.set_flag(self, flag_bits);
    }
    /// Forwards to the flag setter.
    fn set_all_flags(&self, all_flags: u32) {
        self.sign.set_all_flags(self, all_flags);
    }
    fn clear_flag(&self, flag_bits: u32) {
        self.sign.prop.occ.clear_flag(self, flag_bits);
    }
    framework::delegate! { to self.sign.prop.occ;
        fn is_flag_set(&self, flag_set: u32) -> bool;
        fn get_flags(&self) -> u32;
        fn creation_serial(&self) -> u64;
    }
}

/// Moves the translation, the world box and both pick boxes in x and z, then the prop base (its box and cached cell
/// box). The board and glyph geometry is relative to the translation and stays.
impl av_iface::world_translate::WorldTranslate for SignpostOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let mv = |b: BoundingBox| bbox([b.min.x + dx, b.min.y, b.min.z + dz], [b.max.x + dx, b.max.y, b.max.z + dz]);
        {
            let mut t = self.transform.borrow_mut();
            t.trans_scale[0] += dx;
            t.trans_scale[2] += dz;
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
        }
        self.world_bounds.set(mv(self.world_bounds.get()));
        let [a, b] = self.pick_bounds.get();
        self.pick_bounds.set([mv(a), mv(b)]);
        self.prop.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn all_world_boxes_and_the_translation_move() {
        let s = SignpostOccupant::new();
        s.transform.borrow_mut().trans_scale = [32.0, 4.0, 48.0, 1.0];
        s.world_bounds.set(bbox([30.0, 4.0, 46.0], [34.0, 9.0, 50.0]));
        s.pick_bounds.set([bbox([30.0, 4.0, 46.0], [34.0, 9.0, 47.0]), bbox([30.0, 4.0, 49.0], [34.0, 9.0, 50.0])]);
        s.prop.set_bounding_box(&[30.0, 4.0, 46.0], &[34.0, 9.0, 50.0]);
        s.translate_world(2, -3);
        assert_eq!(s.transform.borrow().trans_scale, [64.0, 4.0, 0.0, 1.0]);
        let wb = s.world_bounds.get();
        assert_eq!([wb.min.x, wb.min.y, wb.min.z], [62.0, 4.0, -2.0]);
        assert_eq!([wb.max.x, wb.max.y, wb.max.z], [66.0, 9.0, 2.0]);
        let [p0, p1] = s.pick_bounds.get();
        assert_eq!([p0.min.x, p0.min.z, p0.max.x, p0.max.z], [62.0, -2.0, 66.0, -1.0]);
        assert_eq!([p1.min.x, p1.min.z, p1.max.x, p1.max.z], [62.0, 1.0, 66.0, 2.0]);
        assert_eq!(s.prop.bbox_min.get(), [62.0, 4.0, -2.0]);
        assert_eq!(s.prop.bbox_max.get(), [66.0, 9.0, 2.0]);
    }
}
