//! Animated model instances: a mesh instance that plays its resource's frames, an animated billboard sprite instance, and a helper that fetches a mesh animation model from a resource key.

/// The frame set of the animated instance (`frameset`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FramesetInfo {
    /// The current set.
    pub set: u16,
    /// Frames in a set.
    pub length: u16,
    /// First frame of each set.
    pub starts: Vec<u16>,
    /// Current frame.
    pub frame: u16,
    /// Play mode: 3 loops, 2 ping-pongs, anything else stops at the end.
    pub mode: u8,
    /// Direction: +1 forward, -1 backward, 0 frozen.
    pub direction: i8,
}

impl FramesetInfo {
    /// One step in the current direction; at the end of the set loop (3), turn around (2) or stop. Sets of one frame never move. Always true.
    pub fn increment_frame(&mut self) -> bool {
        let start = u32::from(self.starts[self.set as usize]);
        let end = u32::from(self.length) + start;
        if end <= start + 1 {
            return true;
        }
        if self.direction > 0 {
            let cur = u32::from(self.frame);
            if cur + 1 < end {
                self.frame = (cur + 1).trunc::<u16>();
                return true;
            }
            match self.mode {
                2 => {
                    self.frame = cur.wrapping_sub(1).trunc::<u16>();
                    self.direction = -1;
                }
                3 => self.frame = start.trunc::<u16>(),
                _ => self.direction = 0,
            }
        } else if self.direction < 0 {
            let cur = self.frame;
            if cur > start.trunc::<u16>() {
                self.frame = cur - 1;
                return true;
            }
            match self.mode {
                2 => {
                    self.frame = cur.wrapping_add(1);
                    self.direction = 1;
                }
                3 => self.frame = end.wrapping_add(0xFFFF).trunc::<u16>(),
                _ => self.direction = 0,
            }
        }
        true
    }
}

use std::rc::Rc;

use av_iface::{ModelInstanceAnimatedInterface, ResModelInterface};
use persist::dbpf::TGI;

use crate::sprite_anim::ResSpriteAnimTable;

use framework::x86::cvttss2si64;

fn rd_u32(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}

fn rd_f32(d: &[u8], at: usize) -> f32 {
    f32::from_bits(rd_u32(d, at))
}

/// Sprite table of an animated sprite instance, plus the angle steps derived from its header. Occupies 0x38 bytes.
#[derive(Clone, Debug, Default)]
pub struct AnimatedSpriteTableData {
    /// Holds a counted reference to the table.
    pub table: Option<Rc<ResSpriteAnimTable>>,
    /// `Data() + 0x20`, the first entry; here the offset into the table data
    /// (0 = null).
    pub entries: usize,
    /// 2π / header word 0.
    pub angle_step_0: f32,
    /// The header word at byte 12.
    pub range_start_a: f32,
    /// 2π / header word 1.
    pub angle_step_1: f32,
    /// The header word at byte 20.
    pub range_start_b: f32,
    /// 2π / header word 2.
    pub angle_step_2: f32,
    /// Header word 0.
    pub rows: u32,
    /// The step counts of the two ranges, and their product.
    pub steps_a: i32,
    pub steps_b: i32,
    pub total_steps: i32,
}

impl AnimatedSpriteTableData {
    /// Releases any table already held and zeroes `table` and `entries` (the rest is left as is). A null table stops there.
    /// Otherwise the header is read again before each field: `f24 = w0`, `angle_step_0 = 2π/w0`,
    /// `angle_step_1 = 2π/w1`, `angle_step_2 = 2π/w2`, with the words read as unsigned values.
    /// `range_start_a = h + 0x0C`,
    /// `steps_a = (int)(((h + 0x10) - range_start_a) / angle_step_1 + 0.1f) + 1`,
    /// `range_start_b = h + 0x14`,
    /// `steps_b = (int)(((h + 0x18) - range_start_b) / angle_step_2 + 0.1f) + 1`,
    /// and `total_steps = steps_b * steps_a`.
    /// The float-to-int conversion truncates to 64 bits and keeps the low half.
    /// 2π is 6.2831855f.
    /// A header shorter than 28 bytes reads as zeros, since the table reader never accepts one.
    pub fn init(&mut self, table: Option<&Rc<ResSpriteAnimTable>>) {
        if self.table.is_some() {
            self.table = None;
            self.entries = 0;
        }
        let Some(t) = table else { return };
        self.table = Some(Rc::clone(t));
        self.entries = 0x20;
        let d = t.table();
        let w0 = rd_u32(d, 0);
        self.rows = w0;
        self.angle_step_0 = 6.283_185_5f32 / w0.to_f32_lossy();
        self.angle_step_1 = 6.283_185_5f32 / rd_u32(d, 4).to_f32_lossy();
        self.angle_step_2 = 6.283_185_5f32 / rd_u32(d, 8).to_f32_lossy();
        self.range_start_a = rd_f32(d, 0x0C);
        let steps_a_raw = (rd_f32(d, 0x10) - self.range_start_a) / self.angle_step_1 + 0.1f32;
        self.steps_a = (cvttss2si64(steps_a_raw).trunc::<i32>()).wrapping_add(1);
        self.range_start_b = rd_f32(d, 0x14);
        let v = (rd_f32(d, 0x18) - self.range_start_b) / self.angle_step_2 + 0.1f32;
        self.steps_b = (cvttss2si64(v).trunc::<i32>()).wrapping_add(1);
        self.total_steps = self.steps_b.wrapping_mul(self.steps_a);
    }
}

/// Callback resolving a resource key and interface id to a mesh model.
type ResModelLookup = dyn Fn(&TGI, u32) -> Option<Rc<dyn ResModelInterface>>;

/// Looks up the mesh model for the resource key with type 0x9AD0E7E3, takes its animated model instance (index 0), and releases the model. Returns false when the resource is missing.
/// This crate has no resource manager, so the lookup is supplied as `get_res_model`.
pub fn get_mesh_anim_from_resource_key(
    get_res_model: &ResModelLookup,
    key: &TGI,
    out: &mut Option<Rc<dyn ModelInstanceAnimatedInterface>>,
) -> bool {
    let Some(model) = get_res_model(key, av_iface::IID_IS3_D_RES_MODEL) else { return false };
    let r = model.get_model_instance_animated(0, out);
    drop(model);
    r
}

// Animated billboard instance; occupies 0x1B0 (416) bytes.

use std::cell::RefCell;

use av_iface::{BoundingBox as Box3, Matrix3, Transform, Vector3};

use crate::model::ModelInstanceBasic;
use crate::packed_render_state::PackedRenderStateBits;
use crate::sprite_anim::{ResSpriteAnim, TYPE_SPRITE_ANIM};
use crate::texture_binding::{TextureBindingFactoryInterface, TextureBindingRef};

/// Answers this interface ID directly.
pub const IID_IS3D_MODEL_INSTANCE_ANIMATED: u32 = 0xA818_EDD8;

/// Sine and cosine come from the `x86_64` libm routine `__sincosf_stret`, emulated bit for bit in `framework::x86_libm`.
use framework::x86_libm::sincosf;

/// The frame set the sprite instance points at (a pointer to a [`FramesetInfo`]). The sprite's
/// own code reads `sets` (number of sets), which [`FramesetInfo`] does not carry.
/// Nothing in the sprite's code sets it (the constructor clears it), so in the game it
/// stays null; it is kept for the `SetFrameset`/`SetFrame` branches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpriteFrameset {
    pub info: FramesetInfo,
    /// The number of sets (`starts` has one more entry).
    pub sets: u16,
}

/// Texture frame and the sprite's size and offset, scaled by the zoom's scale.
/// Held in `texture_data`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnimatedSpriteTextureData {
    /// Frame index into the texture binding.
    pub frame: i32,
    /// The sprite's extent: the width, then the height.
    pub width: f32,
    pub height: f32,
    /// Offset of the sprite, x then y.
    pub dx: f32,
    pub dy: f32,
}

/// One vertex of the sprite quad (four of them per sprite).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct SpriteVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// The constructor sets it to 0xFFFFFFFF.
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// What `LoadSpriteResource` asks of the world below av_scene3d: `SL::spRM->GetResource`
/// (slot 0x18) and the `TextureBindingFactoryInterface` system service
/// (`SysServPtr<TextureBindingFactoryInterface, 0xFAC0E219, 0x1AC0E71A>`).
pub trait SpriteResourceSource {
    /// `GetResource(key, 0x29A5D1EC, &anim, 0, 0)`.
    fn get_sprite_anim(&self, key: &TGI) -> Option<Rc<ResSpriteAnim>>;
    /// `GetResource(key, 0x69B6F01C, &table, 0, 0)`.
    fn get_sprite_anim_table(&self, key: &TGI) -> Option<Rc<ResSpriteAnimTable>>;
    /// The texture-binding service (null when the framework or service is missing).
    fn texture_binding_factory(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>>;
}

/// The draw context the sprite's view update reads; `res_com`'s `SpriteDc` implements this trait over the context.
pub trait SpriteDrawContext {
    /// The viewport width, zero-extended and then converted to a float.
    fn viewport_width(&self) -> u32;
    /// When non-null, the value held by that object (world units per pixel).
    fn f28_f158(&self) -> Option<f32>;
    /// View volume of the camera.
    fn camera_view_volume(&self) -> [f32; 6];
    /// Local transform of the camera.
    fn camera_local_xform(&self) -> crate::camera::Xform;
    /// Custom magnification of the camera control.
    fn custom_magnification(&self) -> f32;
}

/// The plain-data state of a [`ModelInstanceAnimatedSprite`]: view setup, frame, playback and the quad.
/// It holds no handles, so it is `Send + Sync`; it lives behind one `RefCell` and no borrow is held across
/// a call into another object.
#[derive(Clone, Debug)]
pub struct SpriteState {
    /// Local bounds.
    pub bounds: Box3,
    /// Zoom and rotation of the view the sprite was set up for (0xFF = none yet).
    pub zoom: u8,
    pub rotation: u8,
    pub render_state: PackedRenderStateBits,
    pub cached_addr: u64,
    /// Frame changed flag and view changed flag.
    pub frame_dirty: bool,
    pub view_dirty: bool,
    /// The transform counter seen by the last quad update.
    pub last_counter: u8,
    pub frame: u8,
    /// Frames per unit of time.
    pub auto_frame_rate: f32,
    /// Frame time accumulator.
    pub frame_accum: f32,
    /// Play mode (3 loop, 2 ping-pong, else stop).
    pub play_mode: u8,
    /// +1, -1 or 0.
    pub direction: i8,
    /// Whether to catch up on every frame during automatic frame updates.
    pub catch_up: bool,
    /// The number of frames, read from the sprite resource.
    pub frame_count: u32,
    /// The scale of each zoom's sprite.
    pub scales: [f32; 5],
    /// The quad.
    pub vertices: [SpriteVertex; 4],
    /// The view data: the quad corners that `update_view` writes and `draw` reads.
    pub view: [u32; 15],
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<SpriteState>();
};

/// An animated billboard: an animated model instance whose frames come from a 3D sprite animation, with one sprite table per zoom.
/// `basic` is the basic model instance; it holds the owner, custom data, count, properties and
/// draw attributes (flags byte, highlight and opacity).
/// Instances are allocated through `Rc`/`Box`; there is no separate pool allocator, with no
/// observable difference.
pub struct ModelInstanceAnimatedSprite {
    pub basic: ModelInstanceBasic,
    pub frameset: RefCell<Option<SpriteFrameset>>,
    /// Counter, flags (bit 0 position, bit 2 rotation), rotation, position and scale.
    pub transform: RefCell<Transform>,
    /// Allocated by the constructor, so never null after it.
    pub texture_data: RefCell<AnimatedSpriteTextureData>,
    /// The plain-data state (view, frame, playback and quad); see [`SpriteState`].
    pub st: RefCell<SpriteState>,
    pub binding: RefCell<Option<TextureBindingRef>>,
    /// One table per zoom, allocated in the constructor and never null.
    /// Unlike the original game, which zeroes only the first 16 bytes of each table, the whole
    /// table is zeroed here.
    pub tables: RefCell<[AnimatedSpriteTableData; 5]>,
}

impl ModelInstanceAnimatedSprite {
    /// Initial state: properties 1, identity transform with scale 1, bounds (0,0,0)-(1,1,1),
    /// zoom and rotation 0xFF, dirty flags 1, a further byte 0xFF, rate 0.001, play mode 3,
    /// direction 1, the frame count and fields through the view data zeroed, five empty tables,
    /// the 20-byte texture data, vertex colors 0xFFFFFFFF, and the packed render state
    /// `PackRenderState(1,1,1,1,1, 1, 0, 3,4,5,4, 0.5f, 1, -1)`.
    pub fn new() -> Self {
        let basic = ModelInstanceBasic::new();
        basic.set_properties(1);
        let v = Vector3::new;
        let transform = Transform {
            generation: 0,
            flags: 0,
            rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
            trans_scale: [0.0, 0.0, 0.0, 1.0],
        };
        let mut rs = PackedRenderStateBits::default();
        rs.pack_render_state(true, true, true, true, true, 1, false, 3, 4, 5, 4, 0.5, 1, -1);
        let vert = SpriteVertex { color: 0xFFFF_FFFF, ..Default::default() };
        let st = SpriteState {
            bounds: Box3 { min: v(0.0, 0.0, 0.0), max: v(1.0, 1.0, 1.0) },
            zoom: 0xFF,
            rotation: 0xFF,
            render_state: rs,
            cached_addr: 0,
            frame_dirty: true,
            view_dirty: true,
            last_counter: 0xFF,
            frame: 0,
            auto_frame_rate: f32::from_bits(0x3A83_126F),
            frame_accum: 0.0,
            play_mode: 3,
            direction: 1,
            catch_up: false,
            frame_count: 0,
            scales: [0.0; 5],
            vertices: [vert; 4],
            view: [0; 15],
        };
        ModelInstanceAnimatedSprite {
            basic,
            frameset: RefCell::new(None),
            transform: RefCell::new(transform),
            texture_data: RefCell::new(AnimatedSpriteTextureData::default()),
            st: RefCell::new(st),
            binding: RefCell::new(None),
            tables: RefCell::new(Default::default()),
        }
    }

    fn flags_byte(&self) -> u8 {
        self.basic.get_draw_attributes()[0].trunc::<u8>()
    }

    fn set_flags_byte(&self, b: u8) {
        let mut a = self.basic.get_draw_attributes();
        a[0] = (a[0] & !0xFF) | u32::from(b);
        self.basic.set_draw_attributes(&a);
    }

    /// Adds a reference through the basic instance.
    pub fn add_ref(&self) -> u32 {
        self.basic.add_ref()
    }

    /// Releases a reference through the basic instance.
    pub fn release(&self) -> u32 {
        self.basic.release()
    }

    /// Answers the animated-instance interface ID with `this` after adding a reference. Any other ID is forwarded to the basic instance, which handles the basic instance interface and ID 1.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid == IID_IS3D_MODEL_INSTANCE_ANIMATED {
            self.add_ref();
            return true;
        }
        self.basic.query_interface(iid)
    }

    /// Stores the position, sets flag bit 0, increments the counter, and returns 1.
    pub fn set_position(&self, p: &Vector3) -> i32 {
        let mut t = self.transform.borrow_mut();
        t.trans_scale[0] = p.x;
        t.trans_scale[1] = p.y;
        t.trans_scale[2] = p.z;
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
        1
    }

    /// Rotation reset of `SetOrientation`: with flag bit 2 set, the identity, the bit
    /// cleared and the counter bumped.
    fn orient_reset(t: &mut Transform) {
        if t.flags & 4 != 0 {
            let v = Vector3::new;
            t.rot = Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] };
            t.flags &= 0xFB;
            t.generation = t.generation.wrapping_add(1);
        }
    }

    /// Columns of the rotation, one each for x, y and z.
    fn col(t: &Transform, c: usize) -> [f32; 3] {
        let r = &t.rot.rows;
        let g = |row: &Vector3| [row.x, row.y, row.z][c];
        [g(&r[0]), g(&r[1]), g(&r[2])]
    }

    fn set_col(t: &mut Transform, c: usize, v: [f32; 3]) {
        for (i, row) in t.rot.rows.iter_mut().enumerate() {
            match c {
                0 => row.x = v[i],
                1 => row.y = v[i],
                _ => row.z = v[i],
            }
        }
    }

    /// One axis step of `SetOrientation` (X: y' = s·z + c·y, z' = z·c − y·s; Y: x' = c·x − s·z,
    /// z' = z·c + x·s; Z: x' = c·x + s·y, y' = y·c − x·s), then flags |= 4 and counter + 1
    /// (the original bumps the counter between steps and once more at the end).
    fn orient_axis(t: &mut Transform, axis: usize, angle: f32) {
        let (s, c) = sincosf(angle);
        let (a, b) = match axis {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        let p = Self::col(t, a);
        let q = Self::col(t, b);
        let (np, nq): ([f32; 3], [f32; 3]) = match axis {
            0 => (std::array::from_fn(|i| s * q[i] + c * p[i]), std::array::from_fn(|i| q[i] * c - p[i] * s)),
            1 => (std::array::from_fn(|i| c * p[i] - s * q[i]), std::array::from_fn(|i| q[i] * c + p[i] * s)),
            _ => (std::array::from_fn(|i| c * p[i] + s * q[i]), std::array::from_fn(|i| q[i] * c - p[i] * s)),
        };
        Self::set_col(t, a, np);
        Self::set_col(t, b, nq);
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(1);
    }

    /// Sets orientation from Euler angles, where a component of -100.0 means 'not given' (NaN counts as given).
    /// If none are given, nothing changes and it returns 0. If all three are given, the matrix is built from scratch (no reset). With one or two given, the rotation is first reset to the identity if flag bit 2 was set, then each given axis rotates the current matrix in X, Y, Z order. Always returns 0.
    pub fn set_orientation(&self, a: &Vector3) -> i32 {
        Self::orient_euler(&mut self.transform.borrow_mut(), a)
    }

    /// Body of the Euler orientation routine on a transform. The sprite and the animated mesh instance share it, each with its own transform.
    pub(crate) fn orient_euler(t: &mut Transform, a: &Vector3) -> i32 {
        let mut m = 0u8;
        if a.x != -100.0 {
            m |= 1;
        }
        if a.y != -100.0 {
            m |= 2;
        }
        if a.z != -100.0 {
            m |= 4;
        }
        match m {
            0 => return 0,
            7 => {
                let (sx, cx) = sincosf(a.x);
                let (sy, cy) = sincosf(a.y);
                let (sz, cz) = sincosf(a.z);
                let cx_sy = cx * sy;
                let sy_sx = sy * sx;
                let r = &mut t.rot.rows;
                r[0].x = cy * cz;
                r[0].y = -(cy * sz);
                r[0].z = sy;
                r[1].x = sy_sx * cz + cx * sz;
                r[1].y = cx * cz - sy_sx * sz;
                r[1].z = -(sx * cy);
                r[2].x = sx * sz - cx_sy * cz;
                r[2].y = cx_sy * sz + sx * cz;
                r[2].z = cx * cy;
                t.flags |= 4;
            }
            _ => {
                Self::orient_reset(t);
                let ang = [a.x, a.y, a.z];
                let axes: Vec<usize> = (0..3).filter(|i| m & (1 << i) != 0).collect();
                let last = axes.len() - 1;
                for (k, &ax) in axes.iter().enumerate() {
                    Self::orient_axis(t, ax, ang[ax]);
                    if k == last {
                        // the final bump happens after the switch, below
                        t.generation = t.generation.wrapping_sub(1);
                    }
                }
            }
        }
        t.generation = t.generation.wrapping_add(1);
        0
    }

    /// Orients the sprite to look from its position toward `target`, with `up` as the up direction: z = normalize(pos − target), x = normalize(up × z), y = z × x, stored as columns x, y, z. Sets flag bit 2, increments the counter by 2, and returns 2.
    pub fn set_orientation_with_up(&self, target: &Vector3, up: &Vector3) -> i32 {
        let mut t = self.transform.borrow_mut();
        let dx = t.trans_scale[0] - target.x;
        let dy = t.trans_scale[1] - target.y;
        let dz = t.trans_scale[2] - target.z;
        let inv_len = 1.0f32 / (dx * dx + dy * dy + dz * dz).sqrt();
        let zx = dx * inv_len;
        let zy = dy * inv_len;
        let zz = inv_len * dz;
        let up_x = up.x;
        let cross_x = up.y * zz - up.z * zy;
        let cross_y = up.z * zx - zz * up_x;
        let cross_z = up_x * zy - up.y * zx;
        let inv_cross = 1.0f32 / (cross_x * cross_x + cross_y * cross_y + cross_z * cross_z).sqrt();
        let xx = cross_x * inv_cross;
        let xy = cross_y * inv_cross;
        let xz = inv_cross * cross_z;
        let yx = zy * xz - zz * xy;
        let yy = zz * xx - zx * xz;
        let yz = zx * xy - zy * xx;
        Self::set_col(&mut t, 0, [xx, xy, xz]);
        Self::set_col(&mut t, 1, [yx, yy, yz]);
        Self::set_col(&mut t, 2, [zx, zy, zz]);
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(2);
        2
    }

    pub(crate) fn rotate(t: &Transform, p: [f32; 3]) -> [f32; 3] {
        let r = &t.rot.rows;
        [
            r[0].x * p[0] + r[0].y * p[1] + r[0].z * p[2],
            r[1].x * p[0] + r[1].y * p[1] + r[1].z * p[2],
            p[0] * r[2].x + p[1] * r[2].y + p[2] * r[2].z,
        ]
    }

    fn point_to_world(&self, p: [f32; 3]) -> [f32; 3] {
        Self::point_to_world_t(&self.transform.borrow(), p)
    }

    /// Rotation, times the scale, plus the position (`ModelPointToWorldPoint`, both classes).
    pub(crate) fn point_to_world_t(t: &Transform, p: [f32; 3]) -> [f32; 3] {
        let r = Self::rotate(t, p);
        let s = t.trans_scale[3];
        [r[0] * s + t.trans_scale[0], r[1] * s + t.trans_scale[1], r[2] * s + t.trans_scale[2]]
    }

    /// Converts a model-space point to world space: rotation, times the scale, plus the position.
    pub fn model_point_to_world_point(&self, p: &mut Vector3) {
        let [x, y, z] = self.point_to_world([p.x, p.y, p.z]);
        *p = Vector3::new(x, y, z);
    }

    /// Same as the point conversion above, on three floats.
    pub fn model_point_to_world_point_xyz(&self, p: &mut [f32; 3]) {
        *p = self.point_to_world(*p);
    }

    /// Converts a model-space vector to world space: rotation only.
    pub fn model_vector_to_world_vector(&self, p: &mut Vector3) {
        let [x, y, z] = Self::rotate(&self.transform.borrow(), [p.x, p.y, p.z]);
        *p = Vector3::new(x, y, z);
    }

    pub fn model_vector_to_world_vector_xyz(&self, p: &mut [f32; 3]) {
        *p = Self::rotate(&self.transform.borrow(), *p);
    }

    /// Sets zoom and rotation from the low bytes of the two ints. If the zero-extended pair equals the stored pair, returns 0. Otherwise stores the low bytes, marks the view dirty, and returns 2.
    pub fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> i32 {
        if i32::from(self.st.borrow().zoom) == zoom && i32::from(self.st.borrow().rotation) == rotation {
            return 0;
        }
        self.st.borrow_mut().zoom = zoom.trunc::<u8>();
        self.st.borrow_mut().rotation = rotation.trunc::<u8>();
        self.st.borrow_mut().view_dirty = true;
        2
    }

    /// Selects a frame set. With no frame sets, or `set >= sets` (compared signed against the u16 count), returns 0.
    /// Otherwise stores the set and its length (`starts[set+1] - starts[set]`). If the set's current frame's low byte differs from the stored frame byte, that frame is copied into it and the frame is marked dirty. Returns 2.
    pub fn set_frameset(&self, set: i32) -> i32 {
        let mut fs = self.frameset.borrow_mut();
        let Some(f) = fs.as_mut() else { return 0 };
        if i32::from(f.sets) <= set {
            return 0;
        }
        let i = i64::from(set).wrap::<usize>();
        f.info.set = set.trunc::<u16>();
        f.info.length = f.info.starts[i + 1].wrapping_sub(f.info.starts[i]);
        let cur = u32::from(f.info.frame);
        if u32::from(self.st.borrow().frame) != cur {
            self.st.borrow_mut().frame = cur.trunc::<u8>();
            self.st.borrow_mut().frame_dirty = true;
        }
        2
    }

    /// Sets the frame. Without a frame set, the low byte is stored as the current frame byte. With one, a frame past the length wraps modulo the length; the set's frame becomes `starts[set] + frame` (16 bits) and is copied to the current frame byte. The frame is marked dirty only
    /// when the current frame byte changes. Always returns 2.
    pub fn set_frame(&self, frame: i32) -> i32 {
        let mut fs = self.frameset.borrow_mut();
        let new = match fs.as_mut() {
            None => frame.cast_unsigned(),
            Some(f) => {
                let len = i32::from(f.info.length);
                let fr = if len < frame { frame.wrapping_rem(len) } else { frame };
                f.info.frame = i32::from(f.info.starts[f.info.set as usize]).wrapping_add(fr).trunc::<u16>();
                u32::from(f.info.frame)
            }
        };
        if u32::from(self.st.borrow().frame) == new {
            return 2;
        }
        self.st.borrow_mut().frame = new.trunc::<u8>();
        self.st.borrow_mut().frame_dirty = true;
        2
    }

    /// Current frame.
    pub fn get_frame(&self) -> i32 {
        i32::from(self.st.borrow().frame)
    }

    /// Frame count.
    pub fn get_frame_count(&self) -> i32 {
        self.st.borrow().frame_count.cast_signed()
    }

    /// Advances the frame. Without a frame set it calls the simple stepper directly. With one, it advances the frame set and copies the set's `frame` into the current frame byte (low byte) when it differs from the stored byte, marking the frame dirty. Always
    /// returns 2.
    pub fn increment_frame(&self) -> i32 {
        let cur = {
            let mut fs = self.frameset.borrow_mut();
            match fs.as_mut() {
                None => None,
                Some(f) => {
                    f.info.increment_frame();
                    Some(u32::from(f.info.frame))
                }
            }
        };
        match cur {
            None => {
                self.increment_frame_simple();
            }
            Some(v) => {
                if u32::from(self.st.borrow().frame) != v {
                    self.st.borrow_mut().frame = v.trunc::<u8>();
                    self.st.borrow_mut().frame_dirty = true;
                }
            }
        }
        2
    }

    /// Simple stepper, used without a frame set. With fewer than 2 frames it does nothing.
    /// Forward: next frame; at the end, loop (3), turn back (2), or stop (direction and accumulator set to 0). Backward: previous frame; at 0 it wraps to the last frame (3); at frame 1 it turns forward (2) or stops.
    /// The frame is marked dirty with 2 or more frames, even when frozen (direction 0). Always returns 1.
    pub fn increment_frame_simple(&self) -> i32 {
        let n = self.get_frame_count();
        if n < 2 {
            return 1;
        }
        let d = self.st.borrow().direction;
        let f = self.st.borrow().frame;
        if d > 0 {
            if i32::from(f) + 1 < n {
                self.st.borrow_mut().frame = f.wrapping_add(1);
            } else {
                // Read first: the arms mutate the state, so no borrow may outlive the read.
                let mode = self.st.borrow().play_mode;
                match mode {
                    3 => self.st.borrow_mut().frame = 0,
                    2 => {
                        self.st.borrow_mut().frame = f.wrapping_sub(1);
                        self.st.borrow_mut().direction = -1;
                    }
                    _ => {
                        self.st.borrow_mut().direction = 0;
                        self.st.borrow_mut().frame_accum = 0.0;
                    }
                }
            }
        } else if d < 0 {
            if f == 0 {
                // Read first: the arms mutate the state, so no borrow may outlive the read.
                let mode = self.st.borrow().play_mode;
                match mode {
                    3 => self.st.borrow_mut().frame = (n.trunc::<u8>()).wrapping_add(255),
                    2 => {
                        self.st.borrow_mut().frame = 1;
                        self.st.borrow_mut().direction = 1;
                    }
                    _ => {
                        self.st.borrow_mut().direction = 0;
                        self.st.borrow_mut().frame_accum = 0.0;
                    }
                }
            } else {
                self.st.borrow_mut().frame = f - 1;
            }
        }
        self.st.borrow_mut().frame_dirty = true;
        1
    }

    /// Sets the automatic frame rate; returns 2.
    pub fn set_auto_frame_rate(&self, rate: f32) -> i32 {
        self.st.borrow_mut().auto_frame_rate = rate;
        2
    }

    /// Advances the animation by `dt`. A rate of -100 becomes -200 via the rate setter; a rate of 0 returns 0.
    /// Accumulates `acc += direction · (rate · dt)`; if |acc| < 1 returns 0.
    /// Below 2 frames: one `increment_frame` step, then `acc -= direction` (read after the call).
    /// From 2 frames: with `catch_up` set, one step per whole frame until |acc| < 1; otherwise one step and acc = 1. Returns 2 after any step.
    /// Known bug, preserved: in the catch-up loop a ping-pong turn flips the direction, so `acc -= direction` moves |acc| away from 1 and the loop never ends.
    /// For example, rate 0.001, acc 0.5, direction -1, frame 2 of 4, dt 4200, mode 2 never terminates.
    pub fn do_auto_frame_update(&self, dt: f32) -> i32 {
        self.do_auto_frame_update_by(dt, &|s| {
            s.increment_frame();
        })
    }

    fn do_auto_frame_update_by(&self, dt: f32, inc: &dyn Fn(&Self)) -> i32 {
        if self.st.borrow().auto_frame_rate == -100.0 {
            self.set_auto_frame_rate(-200.0);
        }
        let rate = self.st.borrow().auto_frame_rate;
        if rate == 0.0 {
            return 0;
        }
        let delta = rate * dt;
        let acc = (i32::from(self.st.borrow().direction).to_f32_lossy()) * delta + self.st.borrow().frame_accum;
        self.st.borrow_mut().frame_accum = acc;
        let a = acc.abs();
        if !(a >= 1.0) {
            return 0;
        }
        if !(a >= 2.0) {
            inc(self);
            let v = (-i32::from(self.st.borrow().direction)).to_f32_lossy() + self.st.borrow().frame_accum;
            self.st.borrow_mut().frame_accum = v;
            return 2;
        }
        if self.st.borrow().catch_up {
            loop {
                inc(self);
                let v = (-i32::from(self.st.borrow().direction)).to_f32_lossy() + self.st.borrow().frame_accum;
                self.st.borrow_mut().frame_accum = v;
                if !(v.abs() >= 1.0) {
                    return 2;
                }
            }
        }
        inc(self);
        self.st.borrow_mut().frame_accum = 1.0;
        2
    }

    /// Stores the low byte of the mode as the play mode.
    pub fn set_play_mode(&self, mode: i32) {
        self.st.borrow_mut().play_mode = mode.trunc::<u8>();
    }

    /// Always returns no animation info.
    pub fn get_anim_info(&self) -> Option<()> {
        None
    }

    /// Sets opacity. Off, -200, or above 0.99 clears the translucency bit of the flags byte and stores 1.0. -100 changes nothing.
    /// Anything else (NaN too) sets the bit and stores the value as the opacity. Returns 2.
    pub fn set_opacity(&self, on: bool, x: f32) -> i32 {
        let mut x = x;
        let f = self.flags_byte();
        if on {
            if x == -100.0 {
                return 2;
            }
            if x != -200.0 && !(x > 0.99) {
                self.set_flags_byte(f | 2);
            } else {
                self.set_flags_byte(f & 0xFD);
                x = 1.0;
            }
        } else {
            self.set_flags_byte(f & 0xFD);
            x = 1.0;
        }
        let mut a = self.basic.get_draw_attributes();
        a[4] = x.to_bits();
        self.basic.set_draw_attributes(&a);
        2
    }

    /// Sets highlight. If already in that state (bit 0 of the flags byte equals `h != 0`, and the highlight byte equals `h`), returns 0.
    /// Otherwise sets bit 0, stores the low byte in the highlight byte, and returns 2.
    pub fn set_highlight(&self, h: i32) -> i32 {
        let f = self.flags_byte();
        let hb = (self.basic.get_draw_attributes()[0] >> 8).trunc::<u8>();
        if u8::from(h != 0) == (f & 1) && i32::from(hb) == h {
            return 0;
        }
        let nf = if h == 0 { f & 0xFE } else { f | 1 };
        let mut a = self.basic.get_draw_attributes();
        a[0] = (a[0] & !0xFFFF) | u32::from(nf) | (u32::from(h.trunc::<u8>()) << 8);
        self.basic.set_draw_attributes(&a);
        2
    }

    /// Sets self-illumination as bit 2 of the flags byte. Returns 0 if unchanged, 2 if changed.
    pub fn set_self_illuminated(&self, on: bool) -> i32 {
        let f = self.flags_byte();
        if ((f & 4) >> 2) ^ u8::from(on) != 1 {
            return 0;
        }
        self.set_flags_byte(if on { f | 4 } else { f & 0xFB });
        2
    }

    /// Loads the sprite animation resource for the key (type 0x29A5D1EC), hands it to the sprite-resource loader, then releases it.
    pub fn load_sprite_resource_key(&self, key: &TGI, src: &dyn SpriteResourceSource) -> bool {
        let _ = TYPE_SPRITE_ANIM; // the IID asked for
        let Some(anim) = src.get_sprite_anim(key) else { return false };
        let r = self.load_sprite_resource(Some(&anim), src);
        drop(anim);
        r
    }

    /// Loads the sprite resource; `None` fails. The frame count comes from the sprite resource.
    /// For each zoom level 0..5 it stores that zoom's scale in `scales` and initialises its table `{header[3], header[4], sprite[z]}` into `tables[z]`, stopping at the first missing one.
    /// All five tables and the texture service are required: the binding `{header[0..3]}` replaces the old binding (the old one is released), and a missing binding is not a failure.
    /// On failure every table loaded so far is cleared (released, with its first 16 bytes zeroed), last first. Returns true only when all tables and a binding are present.
    pub fn load_sprite_resource(&self, anim: Option<&Rc<ResSpriteAnim>>, src: &dyn SpriteResourceSource) -> bool {
        let Some(a) = anim else { return false };
        self.st.borrow_mut().frame_count = a.frame_count;
        let mut loaded = 0usize;
        let mut z = 0usize;
        while z < 5 {
            loaded = z;
            let mut sc = self.st.borrow().scales;
            sc[z] = a.scales[z];
            self.st.borrow_mut().scales = sc;
            let key = TGI { type_id: a.header[3], group_id: a.header[4], instance_id: a.sprites[z] };
            let Some(table) = src.get_sprite_anim_table(&key) else { break };
            self.tables.borrow_mut()[z].init(Some(&table));
            drop(table);
            z += 1;
            loaded = z;
        }
        let factory = src.texture_binding_factory();
        let clear_from = |top: usize| {
            let mut t = self.tables.borrow_mut();
            for i in (0..=top).rev() {
                if t[i].table.is_some() {
                    t[i].table = None;
                    t[i].entries = 0;
                }
            }
        };
        if let Some(f) = factory.as_ref()
            && loaded == 5
        {
            let key = TGI { type_id: a.header[0], group_id: a.header[1], instance_id: a.header[2] };
            let b = f.get_binding_key(&key);
            let old = self.binding.borrow_mut().take();
            drop(old);
            let ok = b.is_some();
            *self.binding.borrow_mut() = b;
            if !ok {
                clear_from(4);
                return false;
            }
            return true;
        }
        if loaded == 0 {
            return false;
        }
        clear_from(loaded - 1);
        false
    }

    /// Returns the entry of the zoom's table for the given view angles. The column is `round(steps_a · (yaw + π − range_start_a) / 2π) mod steps_a`. The row is `round(f24 · pitch' / 2π)`, taken modulo f24 when it is not below f24, where `pitch' = pitch + rotation · 2π · −0.25`, plus 2π when negative. Rounding uses the `+ 12582912.0f` trick (bit pattern minus 0x4B400000). Returns the entry's byte offset into the table data: `entries + (row · total_steps + col · steps_b) · 8`. The third float is unused.
    pub fn get_texture_resource_data(&self, yaw: f32, pitch: f32, _unused: f32, zoom: i32, rotation: i32) -> usize {
        let t = &self.tables.borrow()[(zoom as isize).cast_unsigned()];
        let rows = t.rows;
        let cols = t.steps_a.cast_unsigned();
        let yaw_off = yaw + 3.141_592_7f32 - t.range_start_a;
        let r = ((u64::from(cols).to_f32_lossy()) * yaw_off * 0.159_154_94f32 + 12_582_912.0f32)
            .to_bits()
            .wrapping_add(0xB4C0_0000);
        let col = r % cols;
        let pitch_adj = pitch + (rotation.to_f32_lossy()) * 6.283_185_5f32 * -0.25f32;
        let pitch_wrap = 6.283_185_5f32 + pitch_adj;
        let pitch_norm = if pitch_adj < 0.0 { pitch_wrap } else { pitch_adj };
        let mut row = ((u64::from(rows).to_f32_lossy()) * pitch_norm * 0.159_154_94f32 + 12_582_912.0f32)
            .to_bits()
            .wrapping_add(0xB4C0_0000);
        if row >= rows {
            row %= rows;
        }
        let offset =
            row.wrapping_mul(t.total_steps.cast_unsigned()).wrapping_add(col.wrapping_mul(t.steps_b.cast_unsigned()));
        t.entries.wrapping_add((offset as usize) * 8)
    }

    /// Derives the quad's texture coordinates from the 8-byte entry (frame, log2 of the texture size, x, y, signed width, signed height, dx, dy).
    /// A negative width or height mirrors the quad. Fills `out` with frame, |w|, |h|, dx and dy, scaled by the zoom's scale unless that scale is within 0.0001 of 1.
    /// `step` frames of an animation strip advance the cell along the row, wrapping to the next row and, past the last row, to the next texture frame. The third int is unused.
    pub fn get_texture_data(
        &self,
        zoom: i32,
        step: i32,
        _unused: i32,
        e: &[u8; 8],
        out: &mut AnimatedSpriteTextureData,
    ) {
        let scale = self.st.borrow().scales[(zoom as isize).cast_unsigned()];
        let mut size: u32 = 1u32.wrapping_shl(u32::from(e[1]));
        let w = i32::from(e[4].cast_signed());
        let abs_w = w.wrapping_abs();
        let h = i32::from(e[5].cast_signed());
        let abs_h = h.wrapping_abs();
        let inv_size = 1.0f32 / (size.cast_signed().to_f32_lossy());
        let mut x: u32 = u32::from(e[2]);
        let mut y: i32 = i32::from(e[3]);
        let mut fr = i32::from(e[0]);
        out.frame = fr;
        if step != 0 {
            let max_x = size.wrapping_sub(abs_w.cast_unsigned());
            let max_y = size.wrapping_sub(abs_h.cast_unsigned()).cast_signed();
            let mut advance = (step.cast_unsigned()).wrapping_mul(abs_w.cast_unsigned());
            if advance.wrapping_add(x) > max_x {
                let rem_w = size.wrapping_sub(x);
                let rem = (rem_w.cast_signed()).wrapping_rem(abs_w).cast_unsigned();
                let overflow = advance.wrapping_sub(rem_w);
                y = y.wrapping_add(abs_h);
                if y > max_y {
                    fr = fr.wrapping_add(1);
                    out.frame = fr;
                    y = 0;
                }
                advance = overflow.wrapping_add(rem);
                let step_w = (size.cast_signed()).wrapping_rem(abs_w).cast_unsigned();
                size = size.wrapping_sub(step_w);
                x = 0;
            }
            while advance > max_x {
                advance = advance.wrapping_sub(size);
                y = y.wrapping_add(abs_h);
                if y > max_y {
                    fr = fr.wrapping_add(1);
                    out.frame = fr;
                    y = 0;
                }
            }
            x = advance.wrapping_add(x);
        }
        let x_end = x.wrapping_add(abs_w.cast_unsigned());
        let (x_lo, x_hi) = if w < 0 { (x_end, x) } else { (x, x_end) };
        let y_end = y.wrapping_add(abs_h);
        let left_u = (x_lo.cast_signed().to_f32_lossy()) * inv_size;
        let right_u = (x_hi.cast_signed().to_f32_lossy()) * inv_size;
        let (y_lo, y_hi) = if h < 0 { (y_end, y) } else { (y, y_end) };
        let top_v = (y_lo.to_f32_lossy()) * inv_size;
        let bottom_v = (y_hi.to_f32_lossy()) * inv_size;
        let mut q = self.st.borrow().vertices;
        q[0].u = left_u;
        q[1].u = left_u;
        q[2].u = right_u;
        q[3].u = right_u;
        q[0].v = top_v;
        q[1].v = bottom_v;
        q[2].v = bottom_v;
        q[3].v = top_v;
        self.st.borrow_mut().vertices = q;
        let idx = abs_w.to_f32_lossy();
        let row = abs_h.to_f32_lossy();
        let col = f32::from(e[6].cast_signed());
        let tmp_x = f32::from(e[7].cast_signed());
        out.width = idx;
        out.height = row;
        out.dx = col;
        out.dy = tmp_x;
        let tmp_y = -1.0f32 + scale;
        if !((if tmp_y < 0.0 { -tmp_y } else { tmp_y }) < 0.0001) {
            out.width = idx * scale;
            out.height = row * scale;
            out.dx = col * scale;
            out.dy = tmp_x * scale;
        }
    }

    /// Looks up the entry for the view with `get_texture_resource_data(yaw, pitch, x3, zoom, rotation)` and passes it to `get_texture_data(zoom, step, _, entry, out)`.
    /// The third int is unused and the seventh argument is not read. Returns true when the entry differs from the one kept in the instance, which is then replaced.
    /// The kept entry is held as the address of the entry's bytes inside the table's data; `Rc` keeps that data in place, so it identifies the same entry.
    #[allow(clippy::too_many_arguments)]
    pub fn get_texture_data_for_view(
        &self,
        yaw: f32,
        pitch: f32,
        x3: f32,
        zoom: i32,
        rotation: i32,
        step: i32,
        _a5: i32,
        out: &mut AnimatedSpriteTextureData,
    ) -> bool {
        let off = self.get_texture_resource_data(yaw, pitch, x3, zoom, rotation);
        let (entry, addr) = {
            let tables = self.tables.borrow();
            let t = tables[(zoom as isize).cast_unsigned()]
                .table
                .as_ref()
                .expect("null sprite table (the original dereferences it)");
            let d = t.table();
            let e: [u8; 8] = d[off..off + 8].try_into().unwrap();
            (e, d.as_ptr() as u64 + off as u64)
        };
        self.get_texture_data(zoom, step, 0, &entry, out);
        if self.st.borrow().cached_addr == addr {
            return false;
        }
        self.st.borrow_mut().cached_addr = addr;
        true
    }

    /// Builds the camera-facing quad for the view. World units per pixel come from the context's object or, without one, from the camera's view volume over the viewport width `(r - l) / u32`.
    /// That value is multiplied by the camera control's custom magnification. The top corners and bottom corners are written. The local bounds (`bounds`) are rebuilt from the first pair and then from the negated maxima; the bottom pair is not folded in.
    /// The maxss/minss operand order is kept so NaN and signed zeros match: `maxss d,s` yields `d > s ? d : s`.
    pub fn update_view(&self, ctx: &dyn SpriteDrawContext) {
        #[inline]
        fn maxss(d: f32, s: f32) -> f32 {
            if d > s { d } else { s }
        }
        #[inline]
        fn minss(d: f32, s: f32) -> f32 {
            if d < s { d } else { s }
        }
        let mag = ctx.custom_magnification();
        let scale = if let Some(v) = ctx.f28_f158() {
            v
        } else {
            let vv = ctx.camera_view_volume();
            (vv[1] - vv[0]) / (ctx.viewport_width().to_f32_lossy())
        };
        let xf = ctx.camera_local_xform();
        let r = &xf.rot;
        let td = *self.texture_data.borrow();
        let rem_h = td.height - td.dy;
        let unit = scale / r[4] * mag;
        let (off_x, off_y, off_z) = if 0.0f32 > rem_h {
            (0.0f32, 0.0f32, 0.0f32)
        } else {
            let h_scaled = rem_h * unit / r[5];
            (r[2] * h_scaled, r[5] * h_scaled, h_scaled * r[8])
        };
        let ax = r[0] * scale * mag;
        let ay = r[3] * scale * mag;
        let az = scale * r[6] * mag;
        let y_base = td.dy * unit + off_y;
        let dx_x = ax * td.dx;
        let dx_y = ay * td.dx;
        let dx_z = az * td.dx;
        let w_rem = td.width - td.dx;
        let wx = ax * w_rem;
        let wy = ay * w_rem;
        let wz = w_rem * az;
        let tl_x = off_x - dx_x;
        let tl_y = y_base - dx_y;
        let tl_z = off_z - dx_z;
        let br_x = wx + off_x;
        let br_z = wz + off_z;
        let br_y = y_base + wy;
        // first pair: (v33, v34, v35) folded with 0, then (v39, v44, v41)
        let max_tx = maxss(0.0, tl_x);
        let min_tx = minss(0.0, tl_x);
        let max_ty = maxss(0.0, tl_y);
        let min_ty = minss(0.0, tl_y);
        let max_tz = maxss(0.0, tl_z);
        let min_tz = minss(0.0, tl_z);
        let (max_x, min_x, max_y, min_y, max_z, min_z) = if min_tx > max_tx {
            (br_x, br_x, br_y, br_y, br_z, br_z)
        } else {
            (
                maxss(max_tx, br_x),
                minss(min_tx, br_x),
                maxss(max_ty, br_y),
                minss(min_ty, br_y),
                maxss(max_tz, br_z),
                minss(min_tz, br_z),
            )
        };
        let bottom_y = off_y - rem_h * unit;
        let bottom_l_y = bottom_y - dx_y;
        let bottom_r_y = bottom_y + wy;
        let mut view = self.st.borrow().view;
        for (i, v) in
            [tl_x, tl_y, tl_z, tl_x, bottom_l_y, tl_z, br_x, bottom_r_y, br_z, br_x, br_y, br_z].into_iter().enumerate()
        {
            view[i] = v.to_bits();
        }
        self.st.borrow_mut().view = view;
        // then the negated maxima (x and z; y keeps max_y)
        let nx = -max_x;
        let nz = -max_z;
        let b = if min_x > max_x {
            Box3 { min: Vector3::new(nx, max_y, nz), max: Vector3::new(nx, max_y, nz) }
        } else {
            Box3 {
                min: Vector3::new(minss(min_x, nx), minss(min_y, max_y), minss(min_z, nz)),
                max: Vector3::new(maxss(max_x, nx), max_y, maxss(max_z, nz)),
            }
        };
        self.st.borrow_mut().bounds = b;
    }

    /// Picks the quad (the four `vertices`) as two triangles: first (p0, p1, p2) through the view utilities' triangle pick, and on a miss (p2, p3, p0).
    pub fn pick(&self, ctx: &mut av_iface::PickContext) -> bool {
        let q = self.st.borrow().vertices;
        let p: [[f32; 3]; 4] = std::array::from_fn(|i| [q[i].x, q[i].y, q[i].z]);
        let vu = av_iface::services::ctx().view_utility_statics();
        if vu.triangle_pick(ctx, &p[0], &p[1], &p[2]) {
            return true;
        }
        vu.triangle_pick(ctx, &p[2], &p[3], &p[0])
    }

    /// Returns the texture id of the current texture frame, `binding.ids[frame]`, or 0 when there is no binding.
    pub fn get_sort_value(&self, out: &mut u32) {
        *out = match self.binding.borrow().as_ref() {
            Some(b) => b.texture((self.texture_data.borrow().frame as isize).cast_unsigned()),
            None => 0,
        };
    }

    /// Moves the local bounds to the position, with no rotation or scale.
    pub fn get_world_bounds(&self, out: &mut Box3) {
        let t = self.transform.borrow();
        let b = self.st.borrow().bounds;
        let p = [t.trans_scale[0], t.trans_scale[1], t.trans_scale[2]];
        out.min = Vector3::new(p[0] + b.min.x, p[1] + b.min.y, p[2] + b.min.z);
        out.max = Vector3::new(p[0] + b.max.x, p[1] + b.max.y, p[2] + b.max.z);
    }

    /// Returns the local bounds.
    pub fn get_bounds(&self, out: &mut Box3) {
        *out = self.st.borrow().bounds;
    }

    /// Copies the transform into `out`.
    pub fn get_transform(&self, out: &mut Transform) {
        out.assign(&self.transform.borrow());
    }

    /// Sets the transform to `t`.
    pub fn set_transform(&self, t: &Transform) {
        self.transform.borrow_mut().assign(t);
    }

    /// Returns this object as its own model instance.
    pub fn as_model_instance(&self) -> &Self {
        self
    }
}

/// Creates a sprite instance from the pool, takes a reference, then loads the resource for the key. If loading fails the instance is released, which destroys it, and `None` is returned.
/// Structure differs here: calls on the known concrete class are direct; the resource manager and texture service come in through `SpriteResourceSource`; the instance is an `Rc` of the concrete type, with its reference count still kept by `add_ref`/`release`.
pub fn get_sprite_anim_from_resource_key(
    src: &dyn SpriteResourceSource,
    key: &TGI,
) -> Option<Rc<ModelInstanceAnimatedSprite>> {
    let inst = Rc::new(ModelInstanceAnimatedSprite::new());
    inst.add_ref();
    if !inst.load_sprite_resource_key(key, src) {
        inst.release();
        return None;
    }
    Some(inst)
}

impl Default for ModelInstanceAnimatedSprite {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ModelInstanceAnimatedSprite {
    /// Releases and frees each zoom table (0..5), deletes the texture data, and releases the binding. The base instance's drop then runs (the field's own `Drop`).
    fn drop(&mut self) {
        for t in self.tables.get_mut().iter_mut() {
            t.table = None;
        }
        self.binding.get_mut().take();
    }
}

/// Draw uses the draw context on top of what `update_view` reads. The context lives above av_scene3d (`dyn Any` in av_iface). This trait is implemented there, and each method stands for the draw-context function of the same name.
pub trait SpriteDrawTarget: SpriteDrawContext {
    /// The zoom (an int).
    fn zoom(&self) -> i32;
    /// The rotation (an int).
    fn rotation(&self) -> i32;
    /// Resets the model-view transform.
    fn reset_model_view_transform(&self);
    /// Sets the model shade for the instance from `color`.
    fn set_model_shade(&self, inst: &ModelInstanceAnimatedSprite, color: &Vector3);
    /// Sets the self-lit shade from `color`.
    fn set_self_lit_shade(&self, color: &Vector3);
    /// Sets the render state from `rs`.
    fn set_render_state(&self, rs: &PackedRenderStateBits);
    /// Sets the transparency to `alpha`.
    fn set_transparency(&self, alpha: f32);
    /// Sets the alpha test to `func` with `reference`.
    fn set_alpha_func(&self, func: i32, reference: f32);
    /// Sets `texture` on the given stage.
    fn set_texture(&self, texture: u32, stage: u32);
    /// Draws the quad as primitives.
    fn draw_prims(&self, prim: i32, format: i32, count: u32, vertices: &[SpriteVertex; 4]);
    /// Resets the shade.
    fn reset_shade(&self);
    /// Resets the transparency.
    fn reset_transparency(&self);
}

/// Bit-exact `asinf` and `atan2f` from the `x86_64` libm, provided by `framework::x86_libm`.
use framework::x86_libm::{asinf as asinf_x86, atan2f as atan2f_x86};

impl ModelInstanceAnimatedSprite {
    /// Draws the sprite. Does nothing when `force` is set or the zoom is below 2.
    /// A new zoom, a new rotation (compared as ints with the stored zoom and rotation bytes), a dirty view flag or a frame change flag stores the view
    /// and picks the texture frame with `get_texture_data(asinf(r[1].z), atan2f(r[2].z, r[0].z), 0, zoom, rotation, frame, 0, texture_data)`.
    /// Then `update_view` runs when the view is dirty, and the frame change flag is cleared. A dirty view, or a transform counter other than the one kept with the last update,
    /// moves the quad: each corner plus the position goes into the `vertices` (24 bytes apart).
    /// Then it draws: model-view reset; shade (self-lit when bit 2 of the flags byte is set); render state. With bit 1 set it applies the transparency value and `set_alpha_func(4, alpha * 0.5)`.
    /// It then sets the binding's texture for the frame, calls `draw_prims(2, 10, 4, quad)`, and resets the shade and transparency. Always returns true.
    pub fn draw(&self, ctx: &dyn SpriteDrawTarget, force: bool) -> bool {
        if force || ctx.zoom() < 2 {
            return true;
        }
        let mut moved = false;
        let mut pick = true;
        if !self.st.borrow().view_dirty {
            if ctx.zoom() == i32::from(self.st.borrow().zoom) {
                moved = ctx.rotation() != i32::from(self.st.borrow().rotation);
                self.st.borrow_mut().view_dirty = moved;
                if !moved && !self.st.borrow().frame_dirty {
                    pick = false;
                }
            } else {
                self.st.borrow_mut().view_dirty = true;
            }
        }
        if pick {
            let zoom = ctx.zoom().trunc::<u8>();
            self.st.borrow_mut().zoom = zoom;
            let rotation = ctx.rotation().trunc::<u8>();
            self.st.borrow_mut().rotation = rotation;
            let (r0z, r1z, r2z) = {
                let t = self.transform.borrow();
                (t.rot.rows[0].z, t.rot.rows[1].z, t.rot.rows[2].z)
            };
            let yaw = asinf_x86(r1z);
            let pitch = atan2f_x86(r2z, r0z);
            let mut td = *self.texture_data.borrow();
            let frame = i32::from(self.st.borrow().frame);
            self.get_texture_data_for_view(yaw, pitch, 0.0, i32::from(zoom), i32::from(rotation), frame, 0, &mut td);
            *self.texture_data.borrow_mut() = td;
            moved = false;
            if self.st.borrow().view_dirty {
                self.update_view(ctx);
                moved = self.st.borrow().view_dirty;
            }
            self.st.borrow_mut().frame_dirty = false;
        }
        let counter = self.transform.borrow().generation;
        if moved || self.st.borrow().last_counter != counter {
            let pos = self.transform.borrow().trans_scale;
            let view = self.st.borrow().view;
            let mut verts = self.st.borrow().vertices;
            for (i, v) in verts.iter_mut().enumerate() {
                v.x = f32::from_bits(view[3 * i]) + pos[0];
                v.y = f32::from_bits(view[3 * i + 1]) + pos[1];
                v.z = f32::from_bits(view[3 * i + 2]) + pos[2];
            }
            self.st.borrow_mut().vertices = verts;
            self.st.borrow_mut().last_counter = self.transform.borrow().generation;
            self.st.borrow_mut().view_dirty = false;
        }
        ctx.reset_model_view_transform();
        let a = self.basic.get_draw_attributes();
        let color = Vector3::new(f32::from_bits(a[1]), f32::from_bits(a[2]), f32::from_bits(a[3]));
        if a[0] & 4 == 0 {
            ctx.set_model_shade(self.as_model_instance(), &color);
        } else {
            ctx.set_self_lit_shade(&color);
        }
        let render_state = self.st.borrow().render_state;
        ctx.set_render_state(&render_state);
        let a = self.basic.get_draw_attributes();
        if a[0] & 2 != 0 {
            ctx.set_transparency(f32::from_bits(a[4]));
            let a = self.basic.get_draw_attributes();
            ctx.set_alpha_func(4, f32::from_bits(a[4]) * 0.5f32);
        }
        let frame = self.texture_data.borrow().frame;
        let tex = self
            .binding
            .borrow()
            .as_ref()
            .expect("null texture binding (the original dereferences +0xE0)")
            .texture((frame as isize).cast_unsigned());
        ctx.set_texture(tex, 0);
        let vertices = self.st.borrow().vertices;
        ctx.draw_prims(2, 10, 4, &vertices);
        ctx.reset_shade();
        ctx.reset_transparency();
        true
    }
}

use crate::camera::Xform;
use crate::model::ModelInstance;
use crate::res_model::{AnimInfo, ModelData, ResModel};
use framework::cast::*;

/// Outside services used by the animated model instance: the resource manager's zoom-and-rotation setter, and the texture binding factory that model frames bind their textures with (passed to `get_model_frame` as a parameter).
pub trait MeshAnimServices {
    /// `SL::spRM->GetResource(key, ResModelInterface 0x9AD0E7E3, &model, 0, 0)` (slot 0x18).
    fn get_res_model(&self, key: &TGI) -> Option<Rc<ResModel>>;
    /// The texture-binding service (`SysServPtr` inside `GetModelFrame`).
    fn texture_binding_factory(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>>;
}

/// The plain-data playback state of a [`ModelInstanceAnimated`]. It holds no handles, so it is
/// `Send + Sync`; it lives behind one `RefCell` and no borrow is held across a call into another object.
#[derive(Clone, Debug)]
pub struct AnimatedState {
    /// The current frame.
    pub frame: u16,
    /// The key `SetZoomAndRotation` loads: its type and group, and its instance.
    pub res_key: TGI,
    pub zoom: u8,
    pub rotation: u8,
    /// Frames per unit of time (-100 = take it from the resource).
    pub auto_frame_rate: f32,
    pub frame_accum: f32,
    /// 3 loops, 2 ping-pong, else stop.
    pub play_mode: u8,
    /// +1, -1 or 0.
    pub direction: i8,
    /// Whether to catch up on every frame during automatic frame updates.
    pub catch_up: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<AnimatedState>();
};

/// A mesh model instance that plays the frames of its resource.
/// Allocation size test: a size of exactly 0x100 goes to the pool, any other size to the general allocator, and a null pointer is ignored. Rust allocates through `Rc`/`Box`, so only the size test is kept ([`Self::uses_pool`]).
/// Dropping runs the base instance's drop. The frame set and zoom table are not freed explicitly; they are dropped with the struct.
pub struct ModelInstanceAnimated {
    pub base: RefCell<ModelInstance>,
    /// The plain-data playback state; see [`AnimatedState`].
    pub st: RefCell<AnimatedState>,
    /// The frame set, which the constructor clears; nothing in the class sets it.
    pub frameset: RefCell<Option<SpriteFrameset>>,
    /// The resource instance ID of each zoom; cleared by the constructor and never set in the class
    /// (so `SetZoomAndRotation` stops at its first test in the game).
    pub zoom_instances: RefCell<Option<Vec<u32>>>,
    /// Unlike the original game, which reaches these services through globals, this instance holds
    /// them.
    pub services: RefCell<Option<Rc<dyn MeshAnimServices>>>,
}

/// The av_scene3d transform as the av_iface Transform image (public for the ModelInstance
/// faces outside av_scene3d, e.g. av_networks' NetworkOccupantModelInstance).
pub fn xform_to_transform(x: &Xform) -> Transform {
    let r = &x.rot;
    let v = Vector3::new;
    Transform {
        generation: x.counter,
        flags: x.flags,
        rot: Matrix3 { rows: [v(r[0], r[1], r[2]), v(r[3], r[4], r[5]), v(r[6], r[7], r[8])] },
        trans_scale: [x.trans[0], x.trans[1], x.trans[2], x.scale],
    }
}

/// The av_iface Transform image into the av_scene3d transform (the inverse of
/// [`xform_to_transform`]).
pub fn transform_to_xform(t: &Transform, x: &mut Xform) {
    x.counter = t.generation;
    x.flags = t.flags;
    for (i, row) in t.rot.rows.iter().enumerate() {
        x.rot[3 * i] = row.x;
        x.rot[3 * i + 1] = row.y;
        x.rot[3 * i + 2] = row.z;
    }
    x.trans = [t.trans_scale[0], t.trans_scale[1], t.trans_scale[2]];
    x.scale = t.trans_scale[3];
}

impl Default for ModelInstanceAnimated {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelInstanceAnimated {
    /// sizeof (`cmpq $0x100` of `operator new`/`delete`).
    pub const SIZEOF: usize = 0x100;

    /// Size test for allocation: true for the pool's size.
    pub fn uses_pool(size: usize) -> bool {
        size == Self::SIZEOF
    }

    /// Creates the instance with its base default-constructed and `frameset`, `zoom_instances` and `res_key` zeroed.
    /// Zoom and rotation are 0xFF, rate is -100 (0xC2C80000), accumulator 0, mode 3, direction 1,
    /// no catch-up, and the low byte of the properties is 1.
    pub fn new() -> Self {
        let mut base = ModelInstance::with_data(ModelData::default());
        base.properties = (base.properties & 0xFF00) | 1;
        ModelInstanceAnimated {
            base: RefCell::new(base),
            st: RefCell::new(AnimatedState {
                frame: 0,
                res_key: TGI { type_id: 0, group_id: 0, instance_id: 0 },
                zoom: 0xFF,
                rotation: 0xFF,
                auto_frame_rate: f32::from_bits(0xC2C8_0000),
                frame_accum: 0.0,
                play_mode: 3,
                direction: 1,
                catch_up: false,
            }),
            frameset: RefCell::new(None),
            zoom_instances: RefCell::new(None),
            services: RefCell::new(None),
        }
    }

    /// Adds a reference to the base.
    pub fn add_ref(&self) -> u32 {
        self.base.borrow().add_ref()
    }

    /// Releases a reference to the base.
    pub fn release(&self) -> u32 {
        self.base.borrow().release()
    }

    /// Answers the animated model instance interface ID (0xA818EDD8) with this object plus an added reference.
    /// Any other ID is forwarded to the base's query.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid == IID_IS3D_MODEL_INSTANCE_ANIMATED {
            self.add_ref();
            return true;
        }
        self.base.borrow().query_interface(iid)
    }

    /// Returns this object as its model instance; null stays null. The object is its own model instance here.
    pub fn as_model_instance(&self) -> &Self {
        self
    }

    /// Fetches the frame through the model resource held by the base, passing `frame` along.
    /// The resource is assumed to be present; a missing one is not handled.
    fn get_model_frame(&self, frame: u32) -> bool {
        let res = self
            .base
            .borrow()
            .res_model
            .clone()
            .expect("cS3DModelInstanceAnimated: null resource (the original calls through it)");
        let svc = self.services.borrow().clone();
        let f = svc.and_then(|s| s.texture_binding_factory()).expect("cIS3DTextureBindingFactory service");
        let mut b = self.base.borrow_mut();
        res.get_model_frame(frame, &mut b.data, &*f)
    }

    fn with_transform<R>(&self, f: impl FnOnce(&mut Transform) -> R) -> R {
        let mut b = self.base.borrow_mut();
        let mut t = xform_to_transform(&b.transform);
        let r = f(&mut t);
        transform_to_xform(&t, &mut b.transform);
        r
    }

    /// Sets the position, marks bit 0 of the flags, and increments the counter. Returns 1.
    pub fn set_position(&self, p: &Vector3) -> i32 {
        let mut b = self.base.borrow_mut();
        b.transform.trans = [p.x, p.y, p.z];
        b.transform.flags |= 1;
        b.transform.counter = b.transform.counter.wrapping_add(1);
        1
    }

    /// Sets the orientation on the transform the same way the sprite does
    /// (see [`ModelInstanceAnimatedSprite::set_orientation`]). Returns 0.
    pub fn set_orientation(&self, a: &Vector3) -> i32 {
        self.with_transform(|t| ModelInstanceAnimatedSprite::orient_euler(t, a))
    }

    /// Sets the orientation from a direction and an up vector: z = normalize(dir), x = normalize(up × z), y = z × x. This differs from the sprite's position-minus-target rule. The columns x, y and z are written, flags |= 4 is set, the counter is incremented, and it returns 2.
    pub fn set_orientation_with_up(&self, dir: &Vector3, up: &Vector3) -> i32 {
        let mut b = self.base.borrow_mut();
        let t = &mut b.transform;
        let (dx, dy, dz) = (dir.x, dir.y, dir.z);
        let inv_len = 1.0f32 / (dx * dx + dy * dy + dz * dz).sqrt();
        let zx = dx * inv_len;
        let zy = dy * inv_len;
        let zz = inv_len * dz;
        let up_x = up.x;
        let cross_x = up.y * zz - up.z * zy;
        let cross_y = up.z * zx - zz * up_x;
        let cross_z = up_x * zy - up.y * zx;
        let inv_cross = 1.0f32 / (cross_x * cross_x + cross_y * cross_y + cross_z * cross_z).sqrt();
        let xx = cross_x * inv_cross;
        let xy = cross_y * inv_cross;
        let xz = inv_cross * cross_z;
        let yx = zy * xz - zz * xy;
        let yy = zz * xx - zx * xz;
        let yz = zx * xy - zy * xx;
        t.rot = [xx, yx, zx, xy, yy, zy, xz, yz, zz];
        t.flags |= 4;
        t.counter = t.counter.wrapping_add(1);
        2
    }

    /// Converts a point from model space to world space using the instance's transform.
    pub fn model_point_to_world_point(&self, p: &mut Vector3) {
        let t = xform_to_transform(&self.base.borrow().transform);
        let [x, y, z] = ModelInstanceAnimatedSprite::point_to_world_t(&t, [p.x, p.y, p.z]);
        *p = Vector3::new(x, y, z);
    }

    /// Converts a model-space point, given as an xyz array, to world space.
    pub fn model_point_to_world_point_xyz(&self, p: &mut [f32; 3]) {
        let t = xform_to_transform(&self.base.borrow().transform);
        *p = ModelInstanceAnimatedSprite::point_to_world_t(&t, *p);
    }

    /// Rotates a vector from model space into world space. Translation is not applied.
    pub fn model_vector_to_world_vector(&self, p: &mut Vector3) {
        let t = xform_to_transform(&self.base.borrow().transform);
        let [x, y, z] = ModelInstanceAnimatedSprite::rotate(&t, [p.x, p.y, p.z]);
        *p = Vector3::new(x, y, z);
    }

    /// Rotates a model-space vector, given as an xyz array, into world space. Translation is not applied.
    pub fn model_vector_to_world_vector_xyz(&self, p: &mut [f32; 3]) {
        let t = xform_to_transform(&self.base.borrow().transform);
        *p = ModelInstanceAnimatedSprite::rotate(&t, *p);
    }

    /// Stores the rotation's low byte first. Returns 0 if there is no zoom table or the zoom is unchanged (compared as an unsigned byte). Otherwise stores the zoom. If the table's instance for that zoom is already the current instance, returns 0. Otherwise switches to that instance: looks up its resource and, if found, fetches its frame (result ignored), swaps in the model resource and releases the old one. Returns 2.
    pub fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> i32 {
        self.st.borrow_mut().rotation = rotation.trunc::<u8>();
        let inst = {
            let t = self.zoom_instances.borrow();
            let Some(t) = t.as_ref() else { return 0 };
            if i32::from(self.st.borrow().zoom) == zoom {
                return 0;
            }
            self.st.borrow_mut().zoom = zoom.trunc::<u8>();
            t[(zoom as isize).cast_unsigned()]
        };
        let mut key = self.st.borrow().res_key;
        if key.instance_id == inst {
            return 0;
        }
        key.instance_id = inst;
        self.st.borrow_mut().res_key = key;
        let svc = self.services.borrow().clone().expect("SL::spRM");
        if let Some(m) = svc.get_res_model(&key) {
            let f = svc.texture_binding_factory().expect("cIS3DTextureBindingFactory service");
            let frame = u32::from(self.st.borrow().frame);
            m.get_model_frame(frame, &mut self.base.borrow_mut().data, &*f);
            self.base.borrow_mut().set_model_resource(Some(m));
        }
        2
    }

    /// Returns 0 if there is no frame set, the set is unchanged (compared as u16), or the set index is at or past the end (signed compare). Otherwise stores the set and its length (`starts[set+1] - starts[set]`). If the set's frame differs from the current frame (u16), fetches that model frame and adopts it on success. Returns 2.
    pub fn set_frameset(&self, set: i32) -> i32 {
        let cur = {
            let mut fs = self.frameset.borrow_mut();
            let Some(f) = fs.as_mut() else { return 0 };
            if i32::from(f.info.set) == set || i32::from(f.sets) <= set {
                return 0;
            }
            let i = (set as isize).cast_unsigned();
            f.info.set = set.trunc::<u16>();
            f.info.length = f.info.starts[i + 1].wrapping_sub(f.info.starts[i]);
            f.info.frame
        };
        if self.st.borrow().frame == cur {
            return 2;
        }
        if self.get_model_frame(u32::from(cur)) {
            self.st.borrow_mut().frame = cur;
        }
        2
    }

    /// Without a frame set: returns 2 if the frame is unchanged (zero-extended compare). Otherwise fetches the model frame; on failure returns 0, on success stores the frame and returns 2.
    /// With a frame set: a frame past the set's length wraps modulo the length. The set's frame becomes `starts[set] + frame` (u16), and the model frame is fetched if it changed, as in `set_frameset`. Always returns 2.
    pub fn set_frame(&self, frame: i32) -> i32 {
        let cur = {
            let mut fs = self.frameset.borrow_mut();
            match fs.as_mut() {
                None => None,
                Some(f) => {
                    let len = i32::from(f.info.length);
                    let fr = if len < frame { frame.wrapping_rem(len) } else { frame };
                    f.info.frame = i32::from(f.info.starts[f.info.set as usize]).wrapping_add(fr).trunc::<u16>();
                    Some(f.info.frame)
                }
            }
        };
        match cur {
            None => {
                if i32::from(self.st.borrow().frame) == frame {
                    return 2;
                }
                if !self.get_model_frame(frame.cast_unsigned()) {
                    return 0;
                }
                self.st.borrow_mut().frame = frame.trunc::<u16>();
                2
            }
            Some(cur) => {
                if self.st.borrow().frame != cur && self.get_model_frame(u32::from(cur)) {
                    self.st.borrow_mut().frame = cur;
                }
                2
            }
        }
    }

    /// Returns the current frame. With a frame set, returns the frame relative to the set's first frame.
    pub fn get_frame(&self) -> i32 {
        match self.frameset.borrow().as_ref() {
            None => i32::from(self.st.borrow().frame),
            Some(f) => i32::from(f.info.frame) - i32::from(f.info.starts[f.info.set as usize]),
        }
    }

    /// Returns the frame set's length if a set is active, otherwise the resource's frame count.
    pub fn get_frame_count(&self) -> i32 {
        match self.frameset.borrow().as_ref() {
            Some(f) => i32::from(f.info.length),
            None => i32::from(self.get_anim_info().num_frames),
        }
    }

    /// Advances the animation one step. With a frame set, advances within the set and loads its frame as `set_frameset` does. Without one, does nothing if there are fewer than 2 frames or the direction is 0.
    /// Forward: advances while below the count. At the end, either loops to frame 0 (returns 3), or with ping-pong turns back one frame and reverses direction to -1 (returns 2), or stops and clears direction and accumulator.
    /// Backward: steps back while above 0. At frame 0, either jumps to the last frame (returns 3), or with ping-pong steps forward one frame and reverses direction to 1 (returns 2), or stops.
    /// Always returns 2 when it advances.
    pub fn increment_frame(&self) -> i32 {
        let cur = {
            let mut fs = self.frameset.borrow_mut();
            fs.as_mut().map(|f| {
                f.info.increment_frame();
                f.info.frame
            })
        };
        if let Some(v) = cur {
            if self.st.borrow().frame != v && self.get_model_frame(u32::from(v)) {
                self.st.borrow_mut().frame = v;
            }
            return 2;
        }
        let n = u32::from(self.get_anim_info().num_frames);
        if n < 2 {
            return 2;
        }
        let f = i32::from(self.st.borrow().frame);
        let d = self.st.borrow().direction;
        // Three-way branch with early returns in each arm; a `match` would not read better.
        #[allow(clippy::comparison_chain)]
        let next = if d > 0 {
            let v = (f + 1).cast_unsigned();
            if v < n {
                self.set_frame(v.cast_signed());
                return 2;
            }
            // Read first: the arms mutate the state, so no borrow may outlive the read.
            let mode = self.st.borrow().play_mode;
            match mode {
                3 => 0,
                2 => {
                    self.set_frame(f - 1);
                    self.st.borrow_mut().direction = -1;
                    return 2;
                }
                _ => {
                    self.st.borrow_mut().direction = 0;
                    self.st.borrow_mut().frame_accum = 0.0;
                    return 2;
                }
            }
        } else if d == 0 {
            return 2;
        } else {
            if f != 0 {
                self.set_frame(f - 1);
                return 2;
            }
            // Read first: the arms mutate the state, so no borrow may outlive the read.
            let mode = self.st.borrow().play_mode;
            match mode {
                3 => (n - 1).cast_signed(),
                2 => {
                    self.set_frame(f + 1);
                    self.st.borrow_mut().direction = 1;
                    return 2;
                }
                _ => {
                    self.st.borrow_mut().direction = 0;
                    self.st.borrow_mut().frame_accum = 0.0;
                    return 2;
                }
            }
        };
        self.set_frame(next);
        2
    }

    /// A rate of -200 selects the resource's rate (u16 times 0.001). Stores the rate and returns 0.
    pub fn set_auto_frame_rate(&self, rate: f32) -> i32 {
        let mut rate = rate;
        if rate == -200.0 {
            rate = f32::from(self.get_anim_info().frame_rate) * 0.001f32;
        }
        self.st.borrow_mut().auto_frame_rate = rate;
        0
    }

    /// Advances auto-frame playback by `dt` using the stored rate, the same logic as the sprite instance's version. Calls this type's `set_auto_frame_rate` and `increment_frame`. A ping-pong turn can keep catching up in an endless loop, as in the sprite version.
    pub fn do_auto_frame_update(&self, dt: f32) -> i32 {
        if self.st.borrow().auto_frame_rate == -100.0 {
            self.set_auto_frame_rate(-200.0);
        }
        let rate = self.st.borrow().auto_frame_rate;
        if rate == 0.0 {
            return 0;
        }
        let delta = rate * dt;
        let acc = (i32::from(self.st.borrow().direction).to_f32_lossy()) * delta + self.st.borrow().frame_accum;
        self.st.borrow_mut().frame_accum = acc;
        let a = acc.abs();
        if !(a >= 1.0) {
            return 0;
        }
        if !(a >= 2.0) {
            self.increment_frame();
            let v = (-i32::from(self.st.borrow().direction)).to_f32_lossy() + self.st.borrow().frame_accum;
            self.st.borrow_mut().frame_accum = v;
            return 2;
        }
        if self.st.borrow().catch_up {
            loop {
                self.increment_frame();
                let v = (-i32::from(self.st.borrow().direction)).to_f32_lossy() + self.st.borrow().frame_accum;
                self.st.borrow_mut().frame_accum = v;
                if !(v.abs() >= 1.0) {
                    return 2;
                }
            }
        }
        self.increment_frame();
        self.st.borrow_mut().frame_accum = 1.0;
        2
    }

    /// Stores the low byte of the mode as the play mode and as the frame set's mode.
    pub fn set_play_mode(&self, mode: i32) {
        self.st.borrow_mut().play_mode = mode.trunc::<u8>();
        if let Some(f) = self.frameset.borrow_mut().as_mut() {
            f.info.mode = mode.trunc::<u8>();
        }
    }

    /// Returns the resource's animation info. Unlike the original, this returns a copy, not a reference.
    pub fn get_anim_info(&self) -> AnimInfo {
        *self
            .base
            .borrow()
            .res_model
            .as_ref()
            .expect("cS3DModelInstanceAnimated::GetAnimInfo: null resource (crash in the original)")
            .anim_info()
    }

    /// Clears the translucency flag and resets opacity to 1.0. Sets the flag again if property bit 2 is set.
    /// If `on` is true and `x <= 0.99` (NaN fails this check), and the sentinel values -100 and -200 do not apply, sets the flag and stores `x`. Returns 2.
    pub fn set_opacity(&self, on: bool, x: f32) -> i32 {
        let mut b = self.base.borrow_mut();
        let cl = b.draw_attributes[0].trunc::<u8>();
        let mut al = cl & 0xFD;
        let put = |a: &mut [u32; 5], v: u8| a[0] = (a[0] & !0xFF) | u32::from(v);
        put(&mut b.draw_attributes, al);
        b.draw_attributes[4] = 1.0f32.to_bits();
        if b.properties & 4 != 0 {
            al = cl | 2;
            put(&mut b.draw_attributes, al);
        }
        if on && x <= 0.99f32 && x != -100.0 && x != -200.0 {
            put(&mut b.draw_attributes, al | 2);
            b.draw_attributes[4] = x.to_bits();
        }
        2
    }

    /// Returns 0 if the highlight is already in this state (the flag matches `h != 0` and the stored byte equals `h`). Otherwise sets the flag and stores the low byte of `h`, and returns 2.
    pub fn set_highlight(&self, h: i32) -> i32 {
        let mut b = self.base.borrow_mut();
        let a = b.draw_attributes[0];
        let f = a.trunc::<u8>();
        if u8::from(h != 0) == (f & 1) && i32::from((a >> 8).trunc::<u8>()) == h {
            return 0;
        }
        let nf = if h == 0 { f & 0xFE } else { f | 1 };
        b.draw_attributes[0] = (a & !0xFFFF) | u32::from(nf) | (u32::from(h.trunc::<u8>()) << 8);
        2
    }

    /// Sets or clears the self-illuminated flag. Returns 0 if unchanged, 2 if changed.
    pub fn set_self_illuminated(&self, on: bool) -> i32 {
        let mut b = self.base.borrow_mut();
        let a = b.draw_attributes[0];
        let f = a.trunc::<u8>();
        if ((f & 4) >> 2) ^ u8::from(on) != 1 {
            return 0;
        }
        let nf = if on { f | 4 } else { f & 0xFB };
        b.draw_attributes[0] = (a & !0xFF) | u32::from(nf);
        2
    }
}

/// What `GetAnimatedModelFromResourceKey` hands back: the sprite or the mesh instance.
pub enum AnimatedModel {
    Sprite(Rc<ModelInstanceAnimatedSprite>),
    Mesh(Rc<dyn ModelInstanceAnimatedInterface>),
}

/// Dispatches by resource type. Sprite animation type 0x29A5D1EC goes to the sprite-animation lookup. 3D model type 0x5AD0E817 goes to the mesh-animation lookup, which leaves `out` untouched on failure. Anything else returns false and leaves `out` untouched.
pub fn get_animated_model_from_resource_key(
    sprite_src: &dyn SpriteResourceSource,
    get_res_model: &ResModelLookup,
    key: &TGI,
    out: &mut Option<AnimatedModel>,
) -> bool {
    match key.type_id {
        0x29A5_D1EC => {
            let o = get_sprite_anim_from_resource_key(sprite_src, key);
            let r = o.is_some();
            *out = o.map(AnimatedModel::Sprite);
            r
        }
        0x5AD0_E817 => {
            let mut o = None;
            let r = get_mesh_anim_from_resource_key(get_res_model, key, &mut o);
            // Writes `out` only when the model instance lookup succeeds. A missing resource or failed frame leaves it unchanged.
            if let Some(m) = o {
                *out = Some(AnimatedModel::Mesh(m));
            }
            r
        }
        _ => false,
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn plain_state_structs_are_send_and_sync() {
        assert_send_sync::<SpriteState>();
        assert_send_sync::<AnimatedState>();
    }

    #[test]
    fn sprite_initial_state_matches_the_constructor_contract() {
        let s = ModelInstanceAnimatedSprite::new();
        let st = s.st.borrow();
        assert_eq!((st.zoom, st.rotation, st.last_counter), (0xFF, 0xFF, 0xFF));
        assert!(st.frame_dirty && st.view_dirty && !st.catch_up);
        assert_eq!((st.play_mode, st.direction, st.frame, st.frame_count), (3, 1, 0, 0));
        assert_eq!(st.auto_frame_rate, f32::from_bits(0x3A83_126F));
        assert!(st.vertices.iter().all(|v| v.color == 0xFFFF_FFFF));
        assert_eq!(st.view, [0; 15]);
    }

    #[test]
    fn sprite_set_zoom_and_rotation_marks_view_dirty_once() {
        let s = ModelInstanceAnimatedSprite::new();
        s.st.borrow_mut().view_dirty = false;
        assert_eq!(s.set_zoom_and_rotation(3, 1), 2);
        assert!(s.st.borrow().view_dirty);
        s.st.borrow_mut().view_dirty = false;
        // The same pair again is a no-op and leaves the flag alone.
        assert_eq!(s.set_zoom_and_rotation(3, 1), 0);
        assert!(!s.st.borrow().view_dirty);
    }

    #[test]
    fn animated_initial_state_and_no_borrow_leaks() {
        let a = ModelInstanceAnimated::new();
        {
            let st = a.st.borrow();
            assert_eq!((st.frame, st.zoom, st.rotation, st.play_mode, st.direction), (0, 0xFF, 0xFF, 3, 1));
            assert!(!st.catch_up);
            assert_eq!(st.auto_frame_rate, -100.0);
        }
        // A mutable borrow succeeds, so no read guard outlived its statement.
        a.st.borrow_mut().frame = 7;
        assert_eq!(a.st.borrow().frame, 7);
    }

    /// Draw target that records how far `draw` got and re-enters the sprite's state the way a real
    /// draw context may.
    struct ProbeTarget {
        reached_render_state: std::cell::Cell<bool>,
    }

    impl SpriteDrawContext for ProbeTarget {
        fn viewport_width(&self) -> u32 {
            100
        }
        fn f28_f158(&self) -> Option<f32> {
            Some(1.0)
        }
        fn camera_view_volume(&self) -> [f32; 6] {
            [0.0, 1.0, 0.0, 1.0, 0.0, 1.0]
        }
        fn camera_local_xform(&self) -> crate::camera::Xform {
            crate::camera::Xform {
                counter: 0,
                flags: 0,
                rot: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                trans: [0.0; 3],
                scale: 1.0,
            }
        }
        fn custom_magnification(&self) -> f32 {
            1.0
        }
    }

    impl SpriteDrawTarget for ProbeTarget {
        fn zoom(&self) -> i32 {
            2
        }
        fn rotation(&self) -> i32 {
            0
        }
        fn reset_model_view_transform(&self) {}
        fn set_model_shade(&self, _: &ModelInstanceAnimatedSprite, _: &Vector3) {}
        fn set_self_lit_shade(&self, _: &Vector3) {}
        fn set_render_state(&self, _: &PackedRenderStateBits) {
            self.reached_render_state.set(true);
        }
        fn set_transparency(&self, _: f32) {}
        fn set_alpha_func(&self, _: i32, _: f32) {}
        fn set_texture(&self, _: u32, _: u32) {}
        fn draw_prims(&self, _: i32, _: i32, _: u32, _: &[SpriteVertex; 4]) {}
        fn reset_shade(&self) {}
        fn reset_transparency(&self) {}
    }

    /// `draw` passed `self.st.borrow().frame` as an argument of `get_texture_data_for_view`, so the
    /// read guard lived through the call and `get_texture_data`'s `borrow_mut` panicked with
    /// "already borrowed". The draw must get past the texture pick (it stops later, at the missing
    /// texture binding, which this test does not provide).
    #[test]
    fn draw_does_not_hold_the_state_borrow_across_the_texture_pick() {
        let s = ModelInstanceAnimatedSprite::new();
        {
            let mut tables = s.tables.borrow_mut();
            let t = &mut tables[2];
            t.table = Some(Rc::new(ResSpriteAnimTable {
                key: TGI { type_id: 0, group_id: 0, instance_id: 0 },
                data: vec![0, 0, 0, 0, 0, 0, 1, 1],
            }));
            t.entries = 0;
            t.rows = 1;
            t.steps_a = 1;
            t.steps_b = 1;
            t.total_steps = 1;
        }
        let ctx = ProbeTarget { reached_render_state: std::cell::Cell::new(false) };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.draw(&ctx, false)));
        assert!(ctx.reached_render_state.get(), "draw panicked before reaching the render state");
        // No guard is left behind either.
        drop(s.st.borrow_mut());
    }
}
