//! Camera object, identified by IID `0xE9C6262A`.
//! Lives in av_iface (re-exported from av_scene3d): the interfaces take the camera by type. Shared as
//! `Rc<RefCell<Camera>>` because the methods take `&mut self`.
//! A plain ref-counted object: `add_ref` and `release` are the only reference-counting entries, and
//! every other method is a direct call. Fields keep their original layout in their docs; `to_bytes`
//! lays them out in the same layout as the object's memory.
//! Two transforms of the same shape: the local transform (position and the orientation `look_at`
//! builds; `local_xform()` returns it) and the view transform, rebuilt from the local one by
//! `update_xform` when the local counter has moved (`view_xform()`).
//! Projection: `set_ortho` stores the volume and bumps `projection_state`; `update_projection`
//! rebuilds the 4x4 matrix and the inverse when `proj_stamp` differs from it. All math is `f32`, with
//! sums regrouped only where IEEE addition commutes.

/// `Camera` IID (the only one besides `Object`).
pub const IID_S3D_CAMERA: u32 = 0xE9C6_262A;

/// The local and view transform blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform {
    /// Change tally (u8, wraps).
    pub counter: u8,
    /// Bit set: 1 translation, 2 scale, 4 rotation.
    pub flags: u8,
    /// 3x3; the columns `LookAt` builds are `(r[0], r[3], r[6])` = x axis,
    /// `(r[1], r[4], r[7])` = y, `(r[2], r[5], r[8])` = z.
    pub rot: [f32; 9],
    pub trans: [f32; 3],
    pub scale: f32,
}

impl Xform {
    const IDENTITY: Xform =
        Xform { counter: 0, flags: 0, rot: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], trans: [0.0; 3], scale: 1.0 };

    fn write(&self, b: &mut [u8], at: usize) {
        b[at] = self.counter;
        b[at + 1] = self.flags;
        for (i, v) in self.rot.iter().chain(&self.trans).chain(std::iter::once(&self.scale)).enumerate() {
            put(b, at + 4 + 4 * i, *v);
        }
    }
}

fn put(b: &mut [u8], at: usize, v: f32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    /// Count of references to this object.
    pub ref_count: u32,
    pub viewport: [f32; 2],
    pub depth_size: f32,
    /// Byte (u8).
    pub subview_on: u8,
    /// x, y, width and height, in that order.
    pub subview: [f32; 4],
    pub local: Xform,
    pub view: Xform,
    /// Local counter the view was built from.
    pub view_stamp: u32,
    /// Projection matrix.
    pub proj: [f32; 16],
    /// Zeroed by the constructor, never written.
    pub unused_e0: [f32; 16],
    /// Inverse projection.
    pub inv: [f32; 16],
    /// `projection_state` the matrices were built for.
    pub proj_stamp: u32,
    /// Target of `look_at`.
    pub look_target: [f32; 3],
    /// Local counter after `look_at` (also refreshed by the look-at and eye-ray getters).
    pub look_stamp: u32,
    /// Up vector for `look_at`.
    pub look_up: [f32; 3],
    pub projection_state: u32,
    /// 1 after `set_ortho`; 2 selects the perspective formulas (nothing in the module sets it).
    pub projection_type: u32,
    /// The `set_ortho` arguments 5, 6, 1, 2, 4 and 3.
    pub near: f32,
    pub far: f32,
    pub left: f32,
    pub right: f32,
    pub v198: f32,
    pub v19c: f32,
    pub viewport_offset: [f32; 2],
    pub depth_offset: f32,
    /// Exists only in Avenue (free camera, not in the original object; `to_bytes` ignores it): when
    /// set, the lazy projection rebuild makes a true perspective instead of `update_projection`.
    /// `None` (the default, and always in Classic mode) keeps every original path as it was.
    pub port_perspective: Option<PortPerspective>,
}

/// Perspective lens of [`Camera::set_port_perspective`] that exists only in Avenue (OpenGL
/// convention, NDC depth -1..1, the same as the original's orthographic matrix).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortPerspective {
    /// Vertical field of view in radians, in (0, pi).
    pub fov_y: f32,
    /// Width over height, > 0.
    pub aspect: f32,
    /// Near plane distance, > 0.
    pub near: f32,
    /// Far plane distance, > near.
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

impl Camera {
    pub fn new() -> Self {
        let mut c = Camera {
            ref_count: 0,
            viewport: [100.0, 100.0],
            depth_size: 65536.0,
            subview_on: 0,
            subview: [0.0, 0.0, 100.0, 100.0],
            local: Xform::IDENTITY,
            view: Xform::IDENTITY,
            view_stamp: 0,
            proj: [0.0; 16],
            unused_e0: [0.0; 16],
            inv: [0.0; 16],
            proj_stamp: 0,
            look_target: [0.0; 3],
            look_stamp: 0,
            look_up: [0.0; 3],
            projection_state: 0,
            projection_type: 0,
            near: 0.0,
            far: 0.0,
            left: 0.0,
            right: 0.0,
            v198: 0.0,
            v19c: 0.0,
            viewport_offset: [0.0; 2],
            depth_offset: 0.0,
            port_perspective: None,
        };
        c.make_identity();
        c.ref_count = 0;
        c.proj_stamp = 0;
        c.projection_state = 1;
        c.projection_type = 0;
        c.near = 1.0;
        c.far = 2.0;
        c.left = -1.0;
        c.right = 1.0;
        c.v198 = 1.0;
        c.v19c = -1.0;
        c
    }

    /// The object bytes as the original lays them out (bytes the original never writes are 0, as in
    /// a zeroed allocation).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = vec![0u8; 0x1B0];
        put_u32(&mut b, 0x08, self.ref_count);
        put(&mut b, 0x0C, self.viewport[0]);
        put(&mut b, 0x10, self.viewport[1]);
        put(&mut b, 0x14, self.depth_size);
        b[0x18] = self.subview_on;
        for i in 0..4 {
            put(&mut b, 0x1C + 4 * i, self.subview[i]);
        }
        self.local.write(&mut b, 0x2C);
        self.view.write(&mut b, 0x64);
        put_u32(&mut b, 0x9C, self.view_stamp);
        for i in 0..16 {
            put(&mut b, 0xA0 + 4 * i, self.proj[i]);
            put(&mut b, 0xE0 + 4 * i, self.unused_e0[i]);
            put(&mut b, 0x120 + 4 * i, self.inv[i]);
        }
        put_u32(&mut b, 0x160, self.proj_stamp);
        for i in 0..3 {
            put(&mut b, 0x164 + 4 * i, self.look_target[i]);
            put(&mut b, 0x174 + 4 * i, self.look_up[i]);
        }
        put_u32(&mut b, 0x170, self.look_stamp);
        put_u32(&mut b, 0x180, self.projection_state);
        put_u32(&mut b, 0x184, self.projection_type);
        for (i, v) in [self.near, self.far, self.left, self.right, self.v198, self.v19c].iter().enumerate() {
            put(&mut b, 0x188 + 4 * i, *v);
        }
        put(&mut b, 0x1A0, self.viewport_offset[0]);
        put(&mut b, 0x1A4, self.viewport_offset[1]);
        put(&mut b, 0x1A8, self.depth_offset);
        b.drain(..8);
        b
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&mut self) -> u32 {
        self.ref_count = self.ref_count.wrapping_add(1);
        self.ref_count
    }

    /// Decrements the count while it is 2 or more and returns the new count. Below 2 the count is left unchanged and 0 is returned; the owner drops the camera on 0.
    pub fn release(&mut self) -> u32 {
        if self.ref_count >= 2 {
            self.ref_count -= 1;
            return self.ref_count;
        }
        0
    }

    /// Answers the camera IID `0xE9C6262A` or the base unknown interface (ID 1) with the camera itself, adding a reference.
    pub fn query_interface(&mut self, iid: u32) -> bool {
        if iid == IID_S3D_CAMERA || iid == 1 {
            self.add_ref();
            return true;
        }
        false
    }

    /// Always returns `true`.
    pub fn init(&mut self) -> bool {
        true
    }

    /// Always returns `true`.
    pub fn shutdown(&mut self) -> bool {
        true
    }

    /// Returns the local transform.
    pub fn local_xform(&mut self) -> &mut Xform {
        &mut self.local
    }

    /// Resets each transform that has its flags set.
    pub fn make_identity(&mut self) {
        for x in [&mut self.local, &mut self.view] {
            if x.flags != 0 {
                let counter = x.counter.wrapping_add(1);
                *x = Xform { counter, ..Xform::IDENTITY };
            }
        }
        self.view_stamp = u32::from(self.local.counter);
    }

    /// Sets the viewport size and also clears the subview.
    pub fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = [w, h];
        self.subview = [0.0, 0.0, w, h];
        self.subview_on = 0;
        self.projection_state = self.projection_state.wrapping_add(2);
    }

    pub fn clear_subview(&mut self) {
        self.subview = [0.0, 0.0, self.viewport[0], self.viewport[1]];
        self.subview_on = 0;
        self.projection_state = self.projection_state.wrapping_add(1);
    }

    pub fn set_depth_size(&mut self, d: f32) {
        self.projection_state = self.projection_state.wrapping_add(1);
        self.depth_size = d;
    }

    pub fn set_subview(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.subview = [x, y, w, h];
        self.subview_on = 1;
        self.projection_state = self.projection_state.wrapping_add(1);
    }

    /// Returns the local translation.
    pub fn position(&self) -> [f32; 3] {
        self.local.trans
    }

    pub fn set_position(&mut self, p: [f32; 3]) {
        self.local.trans = p;
        self.local.flags |= 1;
        self.local.counter = self.local.counter.wrapping_add(1);
    }

    /// Orients the local transform to look from its position toward `target`: z = normalize(position - target), x = normalize(up × z), y = z × x.
    pub fn look_at(&mut self, target: [f32; 3], up: [f32; 3]) {
        let p = self.local.trans;
        let (dx, dy, dz) = (p[0] - target[0], p[1] - target[1], p[2] - target[2]);
        let n = 1.0 / (dx * dx + dy * dy + dz * dz).sqrt();
        let (zx, zy, zz) = (dx * n, dy * n, n * dz);
        let ux = up[0];
        let cx = up[1] * zz - up[2] * zy;
        let cy = up[2] * zx - zz * ux;
        let cz = ux * zy - up[1] * zx;
        let m = 1.0 / (cx * cx + cy * cy + cz * cz).sqrt();
        let (xx, xy, xz) = (cx * m, cy * m, m * cz);
        let yx = zy * xz - zz * xy;
        let yy = zz * xx - zx * xz;
        let yz = zx * xy - zy * xx;
        let r = &mut self.local.rot;
        r[0] = xx;
        r[3] = xy;
        r[6] = xz;
        r[1] = yx;
        r[4] = yy;
        r[7] = yz;
        r[2] = zx;
        r[5] = zy;
        r[8] = zz;
        self.local.flags |= 4;
        self.local.counter = self.local.counter.wrapping_add(2);
        self.look_target = target;
        self.look_up = up;
        self.look_stamp = u32::from(self.local.counter);
    }

    /// Refreshes the look-at stamp only.
    pub fn look_at_target(&mut self) -> [f32; 3] {
        if self.look_stamp != u32::from(self.local.counter) {
            self.look_stamp = u32::from(self.local.counter);
        }
        self.look_target
    }

    /// Returns the view transform.
    pub fn view_xform(&mut self) -> &Xform {
        if self.view_stamp != u32::from(self.local.counter) {
            self.update_xform();
        }
        &self.view
    }

    /// Rebuilds the view transform from the local transform when the local counter has moved.
    pub fn update_xform(&mut self) {
        let old = self.view.counter;
        let l = self.local;
        self.view.rot = l.rot;
        self.view.scale = l.scale;
        self.view.flags = l.flags;
        let (nx, ny, nz) = (-l.trans[0], -l.trans[1], -l.trans[2]);
        self.view.trans = [nx, ny, nz];
        if l.flags & 4 != 0 {
            let r = l.rot;
            self.view.rot = [r[0], r[3], r[6], r[1], r[4], r[7], r[2], r[5], r[8]];
            let tx = (r[0] * nx + r[3] * ny) + r[6] * nz;
            let ty = (r[1] * nx + r[4] * ny) + r[7] * nz;
            let tz = (r[2] * nx + r[5] * ny) + r[8] * nz;
            self.view.trans = [tx, ty, tz];
        }
        if l.flags & 2 != 0 {
            let s = 1.0 / l.scale;
            self.view.scale = s;
            for t in &mut self.view.trans {
                *t *= s;
            }
        }
        self.view.counter = old.wrapping_add(2);
        self.view_stamp = u32::from(self.local.counter);
    }

    pub fn set_viewport_offset(&mut self, o: [f32; 2]) {
        self.projection_state = self.projection_state.wrapping_add(1);
        self.viewport_offset = o;
    }

    pub fn set_depth_offset(&mut self, d: f32) {
        self.projection_state = self.projection_state.wrapping_add(1);
        self.depth_offset = d;
    }

    /// Sets the orthographic volume from the six values, stores it, and bumps the projection state; always returns `true`.
    pub fn set_ortho(&mut self, x1: f32, x2: f32, x3: f32, x4: f32, x5: f32, x6: f32) -> bool {
        self.projection_type = 1;
        self.left = x1;
        self.right = x2;
        self.v19c = x3;
        self.v198 = x4;
        self.near = x5;
        self.far = x6;
        self.projection_state = self.projection_state.wrapping_add(1);
        true
    }

    /// Returns the projection type.
    pub fn projection_type(&self) -> u32 {
        self.projection_type
    }
    /// Returns the projection state.
    pub fn projection_state(&self) -> u32 {
        self.projection_state
    }
    /// Returns the local transform's counter byte.
    pub fn view_state(&self) -> u32 {
        u32::from(self.local.counter)
    }

    /// Returns the view volume shifted by the viewport offset.
    pub fn view_volume(&self) -> [f32; 6] {
        let dx = (self.right - self.left) * self.viewport_offset[0] / self.viewport[0];
        let dy = (self.v19c - self.v198) * self.viewport_offset[1] / self.viewport[1];
        [self.left + dx, dx + self.right, self.v19c - dy, self.v198 - dy, self.near, self.far]
    }

    /// Returns the projection matrix.
    pub fn projection_matrix(&mut self) -> &[f32; 16] {
        if self.proj_stamp != self.projection_state {
            self.refresh_projection();
        }
        &self.proj
    }

    /// Rebuilds the 4x4 projection and its inverse when `proj_stamp` differs from the projection.
    pub fn update_projection(&mut self) {
        let mut id = [0.0f32; 16];
        for i in 0..4 {
            id[5 * i] = 1.0;
        }
        self.proj = id;
        self.inv = id;
        let (right, left) = (self.right, self.left);
        let width = right - left;
        let (top, bottom) = (self.v198, self.v19c);
        let height = top - bottom;
        let (far, near) = (self.far, self.near);
        let depth_range = far - near;
        let offset_x_scaled = self.viewport_offset[0] * -2.0;
        let (subview_w, subview_h) = (self.subview[2], self.subview[3]);
        let offset_y_scaled = -2.0 * self.viewport_offset[1];
        let mut inv_width = 1.0 / width;
        let mut inv_height = 1.0 / height;
        let mut shift_x = offset_x_scaled / subview_w;
        let mut shift_y = offset_y_scaled / subview_h;
        let depth_shift = -self.depth_offset / self.depth_size;
        if self.subview_on != 0 {
            let scale_x = self.viewport[0] / subview_w;
            let scale_y = self.viewport[1] / subview_h;
            inv_height *= scale_y;
            shift_y += (scale_y + -1.0) - (self.subview[1] + self.subview[1]) / subview_h;
            inv_width *= scale_x;
            shift_x += (scale_x + -1.0) + self.subview[0] * -2.0 / subview_w;
        }
        let inv_depth = 1.0 / depth_range;
        let (p, inv) = (&mut self.proj, &mut self.inv);
        if self.projection_type == 2 {
            let two_near = near + near;
            let proj_x = two_near * inv_width;
            p[0] = proj_x;
            let far_scaled = far * two_near;
            let proj_y = two_near * inv_height;
            p[5] = proj_y;
            let proj_z = -(far_scaled * inv_depth);
            p[11] = proj_z;
            let trans_x = (right + left) * inv_width - shift_x;
            p[2] = trans_x;
            let trans_y = (top + bottom) * inv_height - shift_y;
            p[6] = trans_y;
            let trans_z = -((far + near) * inv_depth) - depth_shift;
            p[10] = trans_z;
            p[14] = -1.0;
            p[15] = 0.0;
            let inv_x = 1.0 / proj_x;
            inv[0] = inv_x;
            let inv_y = 1.0 / proj_y;
            inv[5] = inv_y;
            let inv_z = 1.0 / proj_z;
            inv[14] = inv_z;
            inv[3] = inv_x * trans_x;
            inv[15] = inv_z * trans_z;
            inv[11] = -1.0;
            // Stores lane 0 of (v34·v31, 0) at element 7 of the inverse and lane 1 at element 15;
            // the second store overwrites the v35·v32 value written just before.
            inv[7] = inv_y * trans_y;
            inv[15] = 0.0;
        } else {
            let vp_x = (right + left) * inv_width;
            let vp_y = inv_width + inv_width;
            p[0] = vp_y;
            let persp_a = inv_height * 2.0;
            let persp_b = -2.0 * inv_depth;
            p[5] = persp_a;
            p[10] = persp_b;
            let persp_c = shift_x - vp_x;
            p[3] = persp_c;
            let persp_d = bottom + top;
            let persp_e = inv_depth * (near + far);
            let persp_f = shift_y - inv_height * persp_d;
            let persp_g = depth_shift - persp_e;
            p[7] = persp_f;
            p[11] = persp_g;
            let persp_h = 1.0 / vp_y;
            inv[0] = persp_h;
            let persp_i = 1.0 / persp_a;
            let persp_j = 1.0 / persp_b;
            inv[5] = persp_i;
            inv[10] = persp_j;
            inv[3] = -(persp_h * persp_c);
            inv[7] = -(persp_i * persp_f);
            inv[11] = -(persp_j * persp_g);
        }
        self.proj_stamp = self.projection_state;
    }

    /// Maps a screen point (x, y, depth) to world space; returns `None` when |w| < 0.0001.
    pub fn unproject(&mut self, s: [f32; 3]) -> Option<[f32; 3]> {
        let z = s[2];
        let a = (s[0] - self.subview[0]) / self.subview[2];
        let x = a + a + -1.0;
        let h = self.subview[3];
        let b = (self.subview[1] + h - s[1]) / h;
        let y = b + b + -1.0;
        if self.proj_stamp != self.projection_state {
            self.refresh_projection();
        }
        let m = self.inv;
        let w = ((m[12] * x + m[13] * y) + z * m[14]) + m[15];
        if w.abs() < 0.0001 {
            return None;
        }
        let rz = m[8] * x + m[9] * y + m[10] * z + m[11];
        let ry = m[4] * x + m[5] * y + m[6] * z + m[7];
        let rx = x * m[0] + y * m[1] + z * m[2] + m[3];
        let iw = 1.0 / w;
        let (mut ox, mut oy, mut oz) = (rx * iw, ry * iw, iw * rz);
        if self.view_stamp != u32::from(self.local.counter) {
            self.update_xform();
        }
        let v = self.view;
        ox -= v.trans[0];
        oy -= v.trans[1];
        oz -= v.trans[2];
        let k = 1.0 / v.scale;
        let (ox, oy, oz) = (ox * k, oy * k, k * oz);
        let r = v.rot;
        Some([r[0] * ox + r[3] * oy + r[6] * oz, r[1] * ox + r[4] * oy + r[7] * oz, ox * r[2] + oy * r[5] + oz * r[8]])
    }

    /// Maps a world point to screen space (x, y, depth); returns `None` when |w| < 0.0001.
    pub fn project(&mut self, p: [f32; 3]) -> Option<[f32; 3]> {
        let (x, y, z) = (p[0], p[1], p[2]);
        if self.view_stamp != u32::from(self.local.counter) {
            self.update_xform();
        }
        let v = self.view;
        let r = v.rot;
        let vy = x * r[3] + y * r[4] + z * r[5];
        let vx = (r[0] * x + r[1] * y) + r[2] * z;
        let vz = (r[6] * x + r[7] * y) + r[8] * z;
        let s = v.scale;
        let ty = vy * s + v.trans[1];
        let tz = v.trans[2] + s * vz;
        let tx = v.trans[0] + s * vx;
        if self.proj_stamp != self.projection_state {
            self.refresh_projection();
        }
        let m = self.proj;
        let w = ((m[12] * tx + m[13] * ty) + m[14] * tz) + m[15];
        if w.abs() < 0.0001 {
            return None;
        }
        let rz = m[8] * tx + m[9] * ty + m[10] * tz + m[11];
        let ry = m[4] * tx + m[5] * ty + m[6] * tz + m[7];
        let rx = m[0] * tx + ty * m[1] + tz * m[2] + m[3];
        let iw = 1.0 / w;
        Some([
            (rx * iw + 1.0) * self.subview[2] * 0.5 + self.subview[0],
            (1.0 - ry * iw) * self.subview[3] * 0.5 + self.subview[1],
            iw * rz,
        ])
    }

    /// Returns the eye ray (origin and direction) through a screen point.
    /// When a [`PortPerspective`] is set (free camera), the ray is taken from [`Self::port_eye_ray`].
    pub fn eye_ray(&mut self, s: [f32; 2]) -> ([f32; 3], [f32; 3]) {
        if self.port_perspective.is_some() {
            return self.port_eye_ray(s);
        }
        if self.projection_type == 2 {
            let a = s[0] / self.viewport[0];
            let x = a + a + -1.0;
            let h = self.viewport[1];
            let b = (h - s[1]) / h;
            let y = b + b + -1.0;
            let n = self.near;
            let r = self.local.rot;
            let d0 = r[0] * x + r[1] * y - r[2] * n;
            let d1 = r[3] * x + r[4] * y - r[5] * n;
            let d2 = x * r[6] + y * r[7] - n * r[8];
            return (self.local.trans, [-d0, -d1, -d2]);
        }
        let mut origin = self.local.trans;
        if self.look_stamp != u32::from(self.local.counter) {
            self.look_stamp = u32::from(self.local.counter);
        }
        let p = origin;
        let mut dir = [self.look_target[0] - p[0], self.look_target[1] - p[1], self.look_target[2] - p[2]];
        let far_point = self.unproject([s[0], s[1], 1.0]).unwrap_or([0.0; 3]);
        let len2 = (dir[0] * dir[0] + dir[1] * dir[1]) + dir[2] * dir[2];
        if len2 > 0.0 {
            let k = self.far / len2.sqrt();
            dir = [dir[0] * k, dir[1] * k, dir[2] * k];
            for i in 0..3 {
                let e = dir[i] + p[i];
                origin[i] = (far_point[i] - e) + p[i];
            }
        }
        (origin, dir)
    }

    // ---- Exists only in Avenue: free camera (Phase 2B-2). Nothing below exists in the original;
    // Classic never calls it. ----

    /// The lazy rebuild behind `ProjectionMatrix`/`UnProject`/`Project`: the original
    /// `_UpdateProjection` unless a port perspective is set (only in the free camera mode).
    fn refresh_projection(&mut self) {
        match self.port_perspective {
            Some(p) => self.build_port_perspective(p),
            None => self.update_projection(),
        }
    }

    /// Exists only in Avenue: switches the projection to a true perspective (OpenGL, NDC depth
    /// -1..1) and rebuilds `proj`/`inv` now. Rejects (false, nothing changed) non-finite values, a
    /// field of view outside (0, pi), a non-positive aspect or near, or far <= near. The original's
    /// ortho volume (`set_ortho` fields) and `projection_type` stay untouched so
    /// [`Self::clear_port_perspective`] restores the exact original matrices.
    pub fn set_port_perspective(&mut self, fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> bool {
        let ok = [fov_y_rad, aspect, near, far].iter().all(|v| v.is_finite())
            && fov_y_rad > 0.0
            && fov_y_rad < std::f32::consts::PI
            && aspect > 0.0
            && near > 0.0
            && far > near;
        if !ok {
            return false;
        }
        let p = PortPerspective { fov_y: fov_y_rad, aspect, near, far };
        if self.port_perspective != Some(p) {
            self.port_perspective = Some(p);
            self.projection_state = self.projection_state.wrapping_add(1);
        }
        self.build_port_perspective(p);
        true
    }

    /// Exists only in Avenue: drops the port perspective; the next lazy rebuild is the original
    /// projection rebuild (`update_projection`) from the untouched `set_ortho` volume.
    pub fn clear_port_perspective(&mut self) {
        if self.port_perspective.take().is_some() {
            self.projection_state = self.projection_state.wrapping_add(1);
        }
    }

    /// Exists only in Avenue: the perspective set by [`Self::set_port_perspective`], if any.
    pub fn port_perspective(&self) -> Option<PortPerspective> {
        self.port_perspective
    }

    /// The perspective and its exact analytic inverse (computed in f64).
    fn build_port_perspective(&mut self, p: PortPerspective) {
        let (n, f) = (f64::from(p.near), f64::from(p.far));
        let sy = 1.0 / (f64::from(p.fov_y) * 0.5).tan();
        let sx = sy / f64::from(p.aspect);
        let a = (f + n) / (n - f);
        let b = 2.0 * f * n / (n - f);
        let mut m = [0.0f64; 16];
        m[0] = sx;
        m[5] = sy;
        m[10] = a;
        m[11] = b;
        m[14] = -1.0;
        let mut i = [0.0f64; 16];
        i[0] = 1.0 / sx;
        i[5] = 1.0 / sy;
        i[11] = -1.0;
        i[14] = 1.0 / b;
        i[15] = a / b;
        #[allow(clippy::cast_possible_truncation)]
        for k in 0..16 {
            self.proj[k] = m[k] as f32;
            self.inv[k] = i[k] as f32;
        }
        self.proj_stamp = self.projection_state;
    }

    /// Exists only in Avenue: sets the local transform from a rigid row-major view matrix `[R | t]`
    /// (world to camera, camera looking down -z as `look_at` builds it): the local rotation is `R^T`,
    /// the position `-R^T t`; the `look_at` target/up/stamp are refreshed as `look_at` does. Rejects
    /// (false) non-finite or non-orthonormal rotations.
    pub fn set_port_view_matrix(&mut self, view: &[f32; 16], look_target: [f32; 3]) -> bool {
        if !view.iter().chain(look_target.iter()).all(|v| v.is_finite()) {
            return false;
        }
        for r in 0..3 {
            for c in 0..3 {
                let d: f32 = (0..3).map(|k| view[4 * r + k] * view[4 * c + k]).sum();
                let want = if r == c { 1.0 } else { 0.0 };
                if (d - want).abs() > 1e-3 {
                    return false;
                }
            }
        }
        let mut rot = [0.0f32; 9];
        let mut eye = [0.0f32; 3];
        for i in 0..3 {
            for j in 0..3 {
                rot[3 * i + j] = view[4 * j + i];
            }
            eye[i] = -(0..3).map(|j| view[4 * j + i] * view[4 * j + 3]).sum::<f32>();
        }
        self.local.rot = rot;
        self.local.trans = eye;
        self.local.flags |= 5;
        self.local.counter = self.local.counter.wrapping_add(2);
        self.look_target = look_target;
        self.look_up = [view[4], view[5], view[6]];
        self.look_stamp = u32::from(self.local.counter);
        true
    }

    /// Exists only in Avenue: the eye ray through the viewport pixel `s` (y down) under the port
    /// perspective: origin at the camera position, unit direction. Without a port perspective it is
    /// the original [`Self::eye_ray`].
    pub fn port_eye_ray(&mut self, s: [f32; 2]) -> ([f32; 3], [f32; 3]) {
        let Some(p) = self.port_perspective else {
            return self.eye_ray(s);
        };
        let x = 2.0 * f64::from(s[0]) / f64::from(self.viewport[0]) - 1.0;
        let y = 1.0 - 2.0 * f64::from(s[1]) / f64::from(self.viewport[1]);
        let ty = (f64::from(p.fov_y) * 0.5).tan();
        let d = [x * ty * f64::from(p.aspect), y * ty, -1.0];
        let r = self.local.rot.map(f64::from);
        let w = [
            r[0] * d[0] + r[1] * d[1] + r[2] * d[2],
            r[3] * d[0] + r[4] * d[1] + r[5] * d[2],
            r[6] * d[0] + r[7] * d[1] + r[8] * d[2],
        ];
        let len = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
        #[allow(clippy::cast_possible_truncation)]
        let dir = w.map(|v| (v / len) as f32);
        (self.local.trans, dir)
    }
}

impl Drop for Camera {
    fn drop(&mut self) {}
}

#[cfg(test)]
mod tests;
