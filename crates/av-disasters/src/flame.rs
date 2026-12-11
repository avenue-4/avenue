//! One flame (an effect and its placement) of a burning occupant.

use std::rc::Rc;

use ::av_lib::load_save_help::{
    read_s3d_transform, read_s3d_vector3, transform_legacy_load, write_s3d_transform, write_s3d_vector3,
};
use av_api::prelude::ctx;
use av_iface::*;
use framework::cast::*;

/// Effect name used for each fire stage.
pub const STAGE_EFFECTS: [&str; 5] = ["fire_1", "fire_2", "fire_3", "fire_4", "fire_5"];
/// Effect names used for each fire stage when the side flag is set.
pub const STAGE_SIDE_EFFECTS: [&str; 5] = ["wfire_1", "wfire_2", "wfire_3", "wfire_4", "wfire_5"];

/// The effect of a fire stage; stages past the table use its last one.
fn stage_effect(side: bool, stage: u32) -> &'static str {
    let table = if side { &STAGE_SIDE_EFFECTS } else { &STAGE_EFFECTS };
    table[(stage as usize).min(table.len() - 1)]
}

const T0: VisualEffectTransitionType = VisualEffectTransitionType(0);
const T1: VisualEffectTransitionType = VisualEffectTransitionType(1);

fn v3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

/// Flame (sizeof 0x58).
pub struct Flame {
    pub active: bool,
    pub visible: bool,
    /// Picks the stage side effects.
    pub side: bool,
    /// Quarter turns, applied when the transform is updated.
    pub rotation: u32,
    pub position: Vector3,
    pub transform: Transform,
    pub effect: Option<Rc<dyn VisualEffectInterface>>,
}

impl Default for Flame {
    fn default() -> Self {
        Self::new()
    }
}

impl Flame {
    /// Starts inactive with the second flag byte set to 1 and the side flag cleared. Position is zero, the transform is the identity (no rotation, unit scale), and there is no effect.
    pub fn new() -> Self {
        Self {
            active: false,
            visible: true,
            side: false,
            rotation: 0,
            position: v3(0.0, 0.0, 0.0),
            transform: Transform {
                generation: 0,
                flags: 0,
                rot: Matrix3 { rows: [v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0)] },
                trans_scale: [0.0, 0.0, 0.0, 1.0],
            },
            effect: None,
        }
    }

    /// Does nothing without an effect. Otherwise builds a rotation about Y of `rotation * 90.0`, passed to sin/cos as radians, so the angle is deliberately not converted to radians. The f32 operations run in a fixed order, the position is the translation, scale is 1, the two flag bytes are set to 2 and 5, and the transform is pushed to the effect.
    pub fn update_transform(&mut self) {
        let Some(e) = self.effect.clone() else { return };
        let angle = self.rotation.to_f32_lossy() * 90.0f32;
        // Uses the x86 libm `sincosf` from [`framework::x86_libm`], because `f32::sin_cos` is 1 ulp off at rotation 3 (sin 270 gives 0xbe344564 instead of 0xbe344563).
        let (s, c) = framework::x86_libm::sincosf(angle);
        let sin_part = s * 0.0f32;
        let neg_cos = -(c * 0.0f32);
        let zero_sin = sin_part + 0.0f32;
        let zero_prod = sin_part * 0.0f32;
        let diag = 1.0f32 - zero_prod;
        let neg_sin = 0.0f32 - s;
        let t = Transform {
            generation: 2,
            flags: 5,
            rot: Matrix3 { rows: [v3(c, neg_cos, s), v3(zero_sin, diag, neg_cos), v3(neg_sin, zero_sin, c)] },
            trans_scale: [self.position.x, self.position.y, self.position.z, 1.0],
        };
        e.set_effect_transform(&t);
    }

    /// Stops and releases the current effect, then creates the stage's effect (the side variant when the side flag is set) through the effects manager into the effect slot. On success it calls `update_transform` and starts the effect if visible. A stage past the end of the table (a mod's higher maximum stage) uses the last effect.
    pub fn update(&mut self, stage: u32) -> bool {
        if let Some(e) = self.effect.take() {
            e.stop(T0);
        }
        let name = stage_effect(self.side, stage);
        let em = ctx().effects_manager();
        let mut out = None;
        let ok = em.create_visual_effect_by_name(name, &mut out);
        self.effect = out;
        if !ok {
            return false;
        }
        self.update_transform();
        if self.visible
            && let Some(e) = &self.effect
        {
            e.start(T0);
        }
        true
    }

    /// Does nothing when inactive. Otherwise stops the effect if started, releases it, and marks the flame inactive.
    pub fn shutdown(&mut self) {
        if !self.active {
            return;
        }
        if let Some(e) = self.effect.take()
            && e.is_started()
        {
            e.stop(T0);
        }
        self.active = false;
    }

    /// Does nothing if the value is unchanged. Otherwise stores it and, if an effect exists, starts or stops that effect to match.
    pub fn set_visible(&mut self, v: bool) {
        if self.visible == v {
            return;
        }
        self.visible = v;
        let Some(e) = &self.effect else { return };
        if v {
            e.start(T1);
        } else {
            e.stop(T1);
        }
    }

    /// Writes version 3 as a u16, then the side flag as one byte, the stage and rotation as u32, the position, and the transform. Returns true if the stream has no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        s.set_uint8(u8::from(self.side));
        s.set_uint32(self.rotation);
        write_s3d_vector3(s, &self.position);
        write_s3d_transform(s, &self.transform);
        !s.get_error()
    }

    /// Fails for versions below 2. Otherwise reads the side flag, rotation, position, and transform (the layout used for version 2). Returns true if the stream has no error.
    pub fn read(&mut self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version < 2 {
            return false;
        }
        let mut b = 0u8;
        s.get_uint8(&mut b);
        self.side = b != 0;
        s.get_uint32(&mut self.rotation);
        read_s3d_vector3(s, &mut self.position);
        if version <= 2 {
            transform_legacy_load(s, &mut self.transform);
        } else {
            read_s3d_transform(s, &mut self.transform);
        }
        !s.get_error()
    }
}

#[cfg(test)]
mod stage_guard_tests {
    #[test]
    fn stages_past_the_table_use_the_last_effect() {
        assert_eq!(super::stage_effect(false, 0), "fire_1");
        assert_eq!(super::stage_effect(false, 4), "fire_5");
        assert_eq!(super::stage_effect(false, 9), "fire_5");
        assert_eq!(super::stage_effect(true, u32::MAX), "wfire_5");
    }
}
