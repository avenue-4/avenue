//! Visual effects attached to the registration points ("reg points") of a 3D model: one `VisualEffectInterface`
//! per reg point whose name starts with `fx_`, stored in a `BTreeMap` keyed by name and moved along with the
//! model every frame.
//! The type has no COM interface. It is a member of the occupants that own a model, so its operations are
//! inherent methods.
//! Unlike the original game, `RegEffect::reg_points` holds a copy of the reg point vector rather than a
//! pointer into the resource model, because the model's reg points are read-only after load.
//! The city comes from `av_iface::sl` (set with `ctx().set_city` in tests).

use av_iface::prelude::ctx;
use std::collections::BTreeMap;
use std::rc::Rc;

use av_iface::*;

/// A reg point transform, 28 bytes: translation (3 floats), rotation axis (3 floats), then angle (1 float). It has the same layout as `av_scene3d::RegTransform`; av_lib does not depend on av_scene3d.
pub type RegTransform = [f32; 7];

/// The name prefix that marks a reg point as a visual effect: `fx_`.
pub const K_REG_EFFECT_PREFIX: &str = "fx_";

/// Map value for each effect entry.
#[derive(Default)]
pub struct RegEffect {
    /// A visual effect, owned by this entry: it is released when the effects list is cleared or
    /// this entry is removed.
    pub effect: Option<Rc<dyn VisualEffectInterface>>,
    /// Unlike the original game, this is a copy of the vector rather than a pointer into the resource model,
    /// because the model's reg points are read-only after load.
    pub reg_points: Option<Vec<RegTransform>>,
    /// Name of the visual effect.
    pub name: String,
}

/// One started effect as reported by `get_current_effects`: the effect handle and its current transform.
pub struct CurrentEffectItem {
    pub effect: Option<Rc<dyn VisualEffectInterface>>,
    pub transform: Transform,
}

/// ModelRegEffects (sizeof 0x28).
pub struct ModelRegEffects {
    /// A 3D model instance, shared: a reference is taken in `SetModel` and released at
    /// shutdown.
    pub model: Option<Rc<dyn ModelInstanceInterface>>,
    /// Effects keyed by name. Keys compare byte-wise (common length first, then length), the same order as `String`'s `Ord`.
    pub effects: BTreeMap<String, RegEffect>,
}

/// `SL::spCity`, read from `av_iface::sl` (the SL globals of every crate).
fn sp_city() -> Option<Rc<dyn CityInterface>> {
    ctx().try_city()
}

/// Identity transform: counter and flags 0, identity rotation, zero translation, scale 1.0.
fn identity_transform() -> Transform {
    let mut t = Transform::default();
    t.rot.rows[0].x = 1.0;
    t.rot.rows[1].y = 1.0;
    t.rot.rows[2].z = 1.0;
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t
}

/// Copy of a transform: the counter byte is reset to 0, and the flags, rotation and remaining fields are copied from the source.
fn copy_transform(src: &Transform) -> Transform {
    Transform { generation: 0, flags: src.flags, rot: src.rot, trans_scale: src.trans_scale }
}

/// Rotates the transform by `angle` about `axis`. Implemented as `Transform::rotate` in `av_iface::types`, with tests in that module.
fn transform_rotate(t: &mut Transform, axis: &Vector3, angle: f32) {
    t.rotate(axis, angle);
}

// Assignment is `Transform::assign` in `av_iface::types`: it bumps the counter at offset 0 and copies the rest. av_lib calls it directly from the pylon, signpost and construction occupants' transform getters.

// Multiply-assign is implemented in `av_iface::types`, with unit tests there.
fn transform_mul_assign(t: &mut Transform, rhs: &Transform) {
    t.mul_assign(rhs);
}

/// Reg points of the model's animation info, in map order, as name and transform vector. The map is the model's `reg_points` field inside the anim info.
fn anim_reg_points(anim: *mut AnimInfo) -> Vec<(String, Vec<RegTransform>)> {
    // SAFETY: GetAnimInfo of the port's res models points into a live ResModel.
    let res = unsafe { ::av_scene3d::res_com::res_model_of_anim_info(anim) };
    res.reg_points.iter().map(|(k, v)| (String::from_utf8_lossy(k).into_owned(), v.clone())).collect()
}

/// `strcasecmp(a, b) == 0` (C locale: ASCII case folding).
fn strcasecmp_eq(a: &str, b: &str) -> bool {
    a.as_bytes().eq_ignore_ascii_case(b.as_bytes())
}

/// Returns the model's current animation frame, or 0 when the model is not animated (no animated interface). The interface reference is the Rc, released when it goes out of scope.
fn model_frame(model: &dyn ModelInstanceInterface) -> i32 {
    match model.as_animated() {
        Some(anim) => anim.get_frame(),
        None => 0,
    }
}

/// The reg transform of `frame`: `begin + frame * 28`, sign-extended, and a null test
/// on the result. Unlike the original game, an index outside the vector is skipped like
/// the empty vector (null begin) instead of being read past the end.
fn reg_transform(reg_points: Option<&Vec<RegTransform>>, frame: i32) -> Option<&RegTransform> {
    let rp = reg_points?;
    usize::try_from(i64::from(frame)).ok().and_then(|i| rp.get(i))
}

/// The effect name of a reg point: `None` unless the key starts with `fx_` (case-sensitive). The rest after the prefix is the name; if it starts with an ASCII digit, the part after the first `_` is used.
pub fn reg_effect_name(key: &str) -> Option<String> {
    if !key.as_bytes().starts_with(K_REG_EFFECT_PREFIX.as_bytes()) {
        return None;
    }
    let mut rest = &key.as_bytes()[K_REG_EFFECT_PREFIX.len()..];
    if let Some(&c) = rest.first()
        && c < 0x80
        && c.is_ascii_digit()
        && let Some(p) = rest.iter().position(|&b| b == b'_')
    {
        rest = &rest[p + 1..];
    }
    Some(String::from_utf8_lossy(rest).into_owned())
}

impl Default for ModelRegEffects {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelRegEffects {
    /// Creates an empty instance with no model.
    pub fn new() -> Self {
        Self { model: None, effects: BTreeMap::new() }
    }

    pub fn init(&mut self) -> bool {
        if self.model.is_none() {
            return true;
        }
        self.init_effects_list();
        true
    }

    /// Stops every effect (transition 0) and releases it, in map order, then empties the map.
    pub fn clear_effects_list(&mut self) {
        for e in self.effects.values_mut() {
            if let Some(effect) = e.effect.take() {
                effect.stop(VisualEffectTransitionType(0));
                drop(effect);
            }
        }
        self.effects.clear();
    }

    pub fn shutdown(&mut self) -> bool {
        self.clear_effects_list();
        if let Some(model) = self.model.take() {
            drop(model);
        }
        true
    }

    /// Sets the model: shuts down first (which drops the old model), then takes a reference to the new one. Does not call init.
    pub fn set_model(&mut self, model: Option<&Rc<dyn ModelInstanceInterface>>) {
        let same = |a: Option<&Rc<dyn ModelInstanceInterface>>, b: Option<&Rc<dyn ModelInstanceInterface>>| match (a, b)
        {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
            _ => false,
        };
        if same(self.model.as_ref(), model) {
            return;
        }
        self.shutdown();
        let old = self.model.take();
        if same(old.as_ref(), model) {
            self.model = old;
            return;
        }
        self.model = model.cloned();
        drop(old);
    }

    /// Returns the stored model.
    pub fn get_model(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.model.clone()
    }

    /// Shared body of both update methods: for each started effect, sets its source transform to the model's transform composed with the reg point's transform for the current frame. `after` runs on each effect right after.
    fn update_effects(&self, mut after: impl FnMut(&Rc<dyn VisualEffectInterface>)) -> bool {
        let Some(model) = self.model.as_ref() else { return true };
        if self.effects.is_empty() {
            return true;
        }
        let mut world = identity_transform();
        model.get_transform(&mut world);
        let frame = model_frame(&**model);
        for e in self.effects.values() {
            let Some(effect) = e.effect.as_ref() else { continue };
            if !effect.is_started() {
                continue;
            }
            let mut local = identity_transform();
            if let Some(t) = reg_transform(e.reg_points.as_ref(), frame) {
                transform_rotate(&mut local, &Vector3::new(t[3], t[4], t[5]), t[6]);
                // Adds the reg point's translation to the current one, in that order.
                local.trans_scale[0] += t[0];
                local.trans_scale[1] += t[1];
                local.trans_scale[2] += t[2];
                local.flags |= 1;
                local.generation = local.generation.wrapping_add(1);
            }
            let mut source = copy_transform(&world);
            transform_mul_assign(&mut source, &local);
            effect.set_source_transform(&source);
            after(effect);
        }
        true
    }

    pub fn update(&mut self) -> bool {
        self.update_effects(|_| {})
    }

    /// Calls `update`, then sets the effect's parameter 15 to `velocity * scale`. The position argument is not read.
    pub fn update_with(&mut self, _position: &Vector3, velocity: &Vector3, scale: f32) -> bool {
        self.update_effects(|effect| {
            let v = Vector3::new(velocity.x * scale, velocity.y * scale, velocity.z * scale);
            effect.set_vector_params(VisualEffectParamType(15), &[v]);
        })
    }

    /// Starts every effect that is not already started, with the given transition.
    pub fn start_all_effects(&mut self, transition: VisualEffectTransitionType) {
        for e in self.effects.values() {
            if let Some(effect) = e.effect.as_ref()
                && !effect.is_started()
            {
                effect.start(transition);
            }
        }
    }

    /// Stops every started effect with the given transition.
    pub fn stop_all_effects(&mut self, transition: VisualEffectTransitionType) {
        for e in self.effects.values() {
            if let Some(effect) = e.effect.as_ref()
                && effect.is_started()
            {
                effect.stop(transition);
            }
        }
    }

    /// Starts each effect whose name matches (case-insensitive), including ones already started. If none matches and `create` is set, adds an effect named `name` and starts it. Returns true when some effect was started.
    pub fn start_named_effects(
        &mut self,
        name: &EngineString,
        transition: VisualEffectTransitionType,
        create: bool,
    ) -> bool {
        let mut found = false;
        for e in self.effects.values() {
            if let Some(effect) = e.effect.as_ref()
                && strcasecmp_eq(&e.name, name.to_char())
            {
                effect.start(transition);
                found = true;
            }
        }
        if !found
            && create
            && let Some(effect) = self.add_reg_effect(name, name)
        {
            effect.start(transition);
            found = true;
        }
        found
    }

    pub fn stop_named_effects(&mut self, name: &EngineString, transition: VisualEffectTransitionType) {
        for e in self.effects.values() {
            if let Some(effect) = e.effect.as_ref()
                && effect.is_started()
                && strcasecmp_eq(&e.name, name.to_char())
            {
                effect.stop(transition);
            }
        }
    }

    pub fn toggle_named_effects(&mut self, name: &EngineString, transition: VisualEffectTransitionType, create: bool) {
        let mut found = false;
        for e in self.effects.values() {
            if let Some(effect) = e.effect.as_ref()
                && strcasecmp_eq(&e.name, name.to_char())
            {
                if effect.is_started() {
                    effect.stop(transition);
                } else {
                    effect.start(transition);
                }
                found = true;
            }
        }
        if found || !create {
            return;
        }
        if let Some(effect) = self.add_reg_effect(name, name) {
            effect.start(transition);
        }
    }

    /// Recreates every matching effect: releases it, creates a new one by name from the city's effects manager, then starts it. If creation fails, the entry is left without an effect.
    pub fn recreate_named_effects(
        &mut self,
        name: &EngineString,
        transition: VisualEffectTransitionType,
        create: bool,
    ) {
        // The original calls spCity without a null test (it would crash); here no city = no manager.
        let Some(manager) = sp_city().and_then(|c| c.get_effects_manager()) else { return };
        let mut found = false;
        for e in self.effects.values_mut() {
            if e.effect.is_none() || !strcasecmp_eq(&e.name, name.to_char()) {
                continue;
            }
            // Release, then the same slot is the out pointer of CreateVisualEffect.
            drop(e.effect.take());
            if manager.create_visual_effect_by_name(name.to_char(), &mut e.effect) {
                if let Some(effect) = e.effect.as_ref() {
                    effect.start(transition);
                }
            } else {
                e.effect = None;
            }
            found = true;
        }
        if found || !create {
            return;
        }
        if let Some(effect) = self.add_reg_effect(name, name) {
            effect.start(transition);
        }
    }

    /// Looks up the model's reg points named `name` and adds the effect `effect_name` with them.
    pub fn add_reg_effect(
        &mut self,
        name: &EngineString,
        effect_name: &EngineString,
    ) -> Option<Rc<dyn VisualEffectInterface>> {
        let reg_points = match self.model.as_ref().and_then(|m| m.get_res_model()) {
            Some(res) => {
                anim_reg_points(res.get_anim_info()).into_iter().find(|(k, _)| k == name.to_char()).map(|(_, v)| v)
            }
            None => None,
        };
        self.add_reg_effect_with(name, effect_name, reg_points)
    }

    /// Returns the effect of the entry `name` (a shared handle), or None.
    pub fn find_reg_effect(&self, name: &EngineString) -> Option<Rc<dyn VisualEffectInterface>> {
        self.effects.get(name.to_char()).and_then(|e| e.effect.clone())
    }

    /// Stops the effect (transition 1) and releases it, then removes the entry.
    pub fn remove_reg_effect(&mut self, name: &EngineString) {
        let Some(e) = self.effects.get_mut(name.to_char()) else { return };
        if let Some(effect) = e.effect.take() {
            effect.stop(VisualEffectTransitionType(1));
            drop(effect);
        }
        self.effects.remove(name.to_char());
    }

    /// Adds one effect per reg point of the model whose name starts with `fx_`, in map order.
    pub fn init_effects_list(&mut self) {
        let Some(model) = self.model.clone() else { return };
        let Some(res) = model.get_res_model() else { return };
        for (key, transforms) in anim_reg_points(res.get_anim_info()) {
            if let Some(effect_name) = reg_effect_name(&key) {
                self.add_reg_effect_with(
                    &EngineString::from_str(&key),
                    &EngineString::from_str(&effect_name),
                    Some(transforms),
                );
            }
        }
    }

    /// Adds or replaces the entry `name`: an existing entry first loses its effect (stopped and released), and a missing one is inserted. Then creates the effect `effect_name` from the city's effects manager. If creation fails, the entry is removed and None is returned. Otherwise the entry keeps the reg points and effect name, and the effect is returned.
    pub fn add_reg_effect_with(
        &mut self,
        name: &EngineString,
        effect_name: &EngineString,
        reg_points: Option<Vec<RegTransform>>,
    ) -> Option<Rc<dyn VisualEffectInterface>> {
        // Fetches the city's effects manager first, without a null check on the city or the manager.
        let manager = sp_city()
            .expect("SL::spCity is null (the original crashes)")
            .get_effects_manager()
            .expect("GetEffectsManager is null (the original crashes)");
        let key = name.to_char().to_string();
        let entry = self.effects.entry(key.clone()).or_default();
        if let Some(effect) = entry.effect.take() {
            effect.stop(VisualEffectTransitionType(1));
            drop(effect);
        }
        entry.effect = None;
        if !manager.create_visual_effect_by_name(effect_name.to_char(), &mut entry.effect) {
            self.effects.remove(&key);
            return None;
        }
        entry.reg_points = reg_points;
        entry.name = effect_name.to_char().to_string();
        entry.effect.clone()
    }

    /// Fills `out` with one item per started effect: its effect handle and the reg point's transform for the current frame (translation assigned, not added). The vector is cleared first, releasing from the back. Returns false when there is no model or no entries.
    pub fn get_current_effects(&mut self, out: &mut Vec<CurrentEffectItem>) -> bool {
        while let Some(item) = out.pop() {
            drop(item);
        }
        let Some(model) = self.model.as_ref() else { return false };
        if self.effects.is_empty() {
            return false;
        }
        let frame = model_frame(&**model);
        for e in self.effects.values() {
            let Some(effect) = e.effect.as_ref() else { continue };
            if !effect.is_started() {
                continue;
            }
            let mut item = CurrentEffectItem { effect: Some(effect.clone()), transform: identity_transform() };
            if let Some(t) = reg_transform(e.reg_points.as_ref(), frame) {
                transform_rotate(&mut item.transform, &Vector3::new(t[3], t[4], t[5]), t[6]);
                item.transform.trans_scale[0] = t[0];
                item.transform.trans_scale[1] = t[1];
                item.transform.trans_scale[2] = t[2];
                item.transform.flags |= 1;
                item.transform.generation = item.transform.generation.wrapping_add(1);
            }
            out.push(CurrentEffectItem { effect: item.effect.clone(), transform: copy_transform(&item.transform) });
        }
        true
    }
}

#[cfg(test)]
mod tests;
