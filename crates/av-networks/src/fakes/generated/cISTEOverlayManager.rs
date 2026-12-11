// Generated fake of the `OverlayManagerInterface` interface. It records calls to a log and returns canned values.
// Usage: `let f = FakeOverlayManagerInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_cisteoverlaymanager; struct FakeOverlayManagerInterface: dyn av_iface::OverlayManagerInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "AddDecal", "AddDecal_2", "AddDecal_3", "AddDecal_4", "AddRingDecal", "AddHeightMap", "AddShadowDecal", "AddShadowDecal_2", "AddShadow", "MoveDecal", "UpdateDecalInfo", "DecalInfo", "RemoveOverlay", "SetOverlayEnabled", "SetOverlayAlpha", "SetOverlayColor", "SetOverlayDrawMode", "SetOverlayFlags", "SetHeightMapParams", "OverlayIsEnabled", "OverlayAlpha", "OverlayColor", "OverlayDrawMode", "OverlayFlags", "GetStatsString"];
    iid Some(0x895d6544);
    impl av_iface::OverlayManagerInterface {
        3 fn add_decal(p0: u32, p1: &Vector2, p2: f32, p3: f32) -> i32 [Arg::Int(u64::from(p0), 4), Arg::Ref(crate::fakes::addr(p1), p1), Arg::F32(p2), Arg::F32(p3)] |v| v.int() as i32;
        4 fn add_decal_key(p0: &PersistResourceKey, p1: &Vector2, p2: f32, p3: f32) -> i32 [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Ref(crate::fakes::addr(p1), p1), Arg::F32(p2), Arg::F32(p3)] |v| v.int() as i32;
        5 fn add_decal_binding(p0: Option<&TextureBindingRef>, p1: &Vector2, p2: f32, p3: f32) -> i32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(x), x), None => Arg::Ptr(0) }, Arg::Ref(crate::fakes::addr(p1), p1), Arg::F32(p2), Arg::F32(p3)] |v| v.int() as i32;
        6 fn add_decal_string_texture(p0: Option<&Rc<dyn CachedStringTextureInterface>>, p1: &Vector2, p2: f32, p3: f32) -> i32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Ref(crate::fakes::addr(p1), p1), Arg::F32(p2), Arg::F32(p3)] |v| v.int() as i32;
        7 fn add_ring_decal(p0: u32, p1: &Vector2, p2: f32, p3: f32) -> i32 [Arg::Int(u64::from(p0), 4), Arg::Ref(crate::fakes::addr(p1), p1), Arg::F32(p2), Arg::F32(p3)] |v| v.int() as i32;
        8 fn add_height_map(p0: u32) -> i32 [Arg::Int(u64::from(p0), 4)] |v| v.int() as i32;
        9 fn add_shadow_decal(p0: u32, p1: &Vector2, p2: f32, p3: f32, p4: bool) -> i32 [Arg::Int(u64::from(p0), 4), Arg::Ref(crate::fakes::addr(p1), p1), Arg::F32(p2), Arg::F32(p3), Arg::Bool(p4)] |v| v.int() as i32;
        10 fn add_shadow_decal_key(p0: &PersistResourceKey, p1: &Vector2, p2: f32, p3: f32, p4: bool) -> i32 [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Ref(crate::fakes::addr(p1), p1), Arg::F32(p2), Arg::F32(p3), Arg::Bool(p4)] |v| v.int() as i32;
        11 fn add_shadow(p0: &TextureBindingRef, p1: i32, p2: &[Vector3], p3: &[Vector2], p4: &BoundingBox, p5: &Transform) -> u32 [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Int(p1 as u64, 4), Arg::Ptr(p2.as_ptr() as usize), Arg::Ptr(p3.as_ptr() as usize), Arg::Ref(crate::fakes::addr(p4), p4), Arg::Ref(crate::fakes::addr(p5), p5)] |v| v.int() as u32;
        12 fn move_decal(p0: u32, p1: &Vector2) [Arg::Int(u64::from(p0), 4), Arg::Ref(crate::fakes::addr(p1), p1)];
        13 fn update_decal_info(p0: u32, p1: &OverlayManagerDecalInfo) [Arg::Int(u64::from(p0), 4), Arg::Ref(crate::fakes::addr(p1), p1)];
        14 fn decal_info(p0: u32, p1: &mut OverlayManagerDecalInfo) [Arg::Int(u64::from(p0), 4), Arg::Mut(crate::fakes::addr(&*p1), p1)];
        15 fn remove_overlay(p0: u32) [Arg::Int(u64::from(p0), 4)];
        16 fn set_overlay_enabled(p0: u32, p1: bool) [Arg::Int(u64::from(p0), 4), Arg::Bool(p1)];
        17 fn set_overlay_alpha(p0: u32, p1: f32) [Arg::Int(u64::from(p0), 4), Arg::F32(p1)];
        18 fn set_overlay_color(p0: u32, p1: &Vector3) [Arg::Int(u64::from(p0), 4), Arg::Ref(crate::fakes::addr(p1), p1)];
        19 fn set_overlay_draw_mode(p0: u32, p1: OverlayManagerDrawMode) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1.0), 1)];
        20 fn set_overlay_flags(p0: u32, p1: u32) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)];
        21 fn set_height_map_params(p0: u32, p1: f32, p2: f32) [Arg::Int(u64::from(p0), 4), Arg::F32(p1), Arg::F32(p2)];
        22 fn overlay_is_enabled(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        23 fn overlay_alpha(p0: u32) -> f32 [Arg::Int(u64::from(p0), 4)] |v| v.f32();
        24 fn overlay_color(p0: u32) -> Vector3 [Arg::Int(u64::from(p0), 4)] |v| (&&&&&crate::fakes::ret::Ret::<Vector3>::new(v, "cISTEOverlayManager::OverlayColor")).value();
        25 fn overlay_draw_mode(p0: u32) -> OverlayManagerDrawMode [Arg::Int(u64::from(p0), 4)] |v| OverlayManagerDrawMode(v.int() as u8);
        26 fn overlay_flags(p0: u32) -> i32 [Arg::Int(u64::from(p0), 4)] |v| v.int() as i32;
        27 fn get_stats_string(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
    }
}
