//! Decoders for the object records of the class streams.
//!
//! Every occupant starts with a common base (counters, flags, type, bounding-box bytes) followed by the property
//! holder; the holder's properties are walked only to reach the exemplar key that ends it.

use super::bytes::Cursor;
use super::snapshot::{Building, ExemplarKey, Flora, LotBaseTexture, NetQuad, NetVertex, PrebuiltNet, Prop};

pub(crate) const CLASS_BUILDING: u32 = 0xa9bd_882d;
pub(crate) const CLASS_PROP: u32 = 0x2977_aa47;
pub(crate) const CLASS_FLORA: u32 = 0xa9c0_5c85;
pub(crate) const CLASS_NETWORK: u32 = 0xc9c0_5c6e;
pub(crate) const CLASS_NETWORK_PREBUILT: u32 = 0x49c1_a034;
pub(crate) const CLASS_LOT_BASE_TEXTURE: u32 = 0xc97f_987c;

/// A property value tagged as an embedded object; its length is not self-describing, so such an occupant is skipped.
const VARIANT_OBJECT_TAG: u32 = 0xa9be_e9ac;

/// Bytes per element of a scalar variant type, `None` for an unknown type.
fn scalar_width(ty: u32) -> Option<usize> {
    Some(match ty {
        0 => 0,
        1 | 5 | 11 | 12 => 1,
        2 | 6 => 2,
        3 | 7 | 9 => 4,
        4 | 8 | 10 => 8,
        _ => return None,
    })
}

/// Bytes per element of an array variant type (the type with bit 15 set).
fn array_width(ty: u32) -> Option<usize> {
    Some(match ty {
        0x8000 | 0x8001 | 0x8005 | 0x800b | 0x8011 => 1,
        0x8002 | 0x8006 | 0x8010 => 2,
        0x8003 | 0x8007 | 0x8009 => 4,
        0x8004 | 0x8008 | 0x800a => 8,
        _ => return None,
    })
}

fn skip_property_value(c: &mut Cursor) -> Option<()> {
    let ty = c.u32()?;
    if let Some(w) = scalar_width(ty) {
        return c.skip(w);
    }
    if ty == 0x800c {
        let len = c.u32()?;
        let count = (len & 0x00ff_ffff) as usize;
        return match len >> 24 {
            0 => c.skip(count),
            0x10 => c.skip(count.checked_mul(2)?),
            _ => None,
        };
    }
    let w = array_width(ty)?;
    let n = c.u32()? as usize;
    c.skip(n.checked_mul(w)?)
}

/// Reads the common occupant base and the property holder; returns the exemplar key and the base's type word.
fn read_base(c: &mut Cursor) -> Option<(u32, ExemplarKey)> {
    if c.u16()? != 4 {
        return None;
    }
    c.skip(2 + 1 + 1)?;
    let occupant_type = c.u32()?;
    c.skip(4)?;
    // Exemplar holder, wrapping the plain holder.
    if c.u16()? != 2 || c.u16()? != 2 {
        return None;
    }
    let count = c.u32()?;
    for _ in 0..count {
        c.skip(4 + 4)?;
        if c.u32()? == VARIANT_OBJECT_TAG {
            return None;
        }
        skip_property_value(c)?;
    }
    let key = ExemplarKey { group: c.u32()?, type_id: c.u32()?, instance: c.u32()? };
    Some((occupant_type, key))
}

fn bbox_center_pos(min: [f32; 3], max: [f32; 3]) -> [f32; 3] {
    [(min[0] + max[0]) * 0.5, min[1], (min[2] + max[2]) * 0.5]
}

pub(crate) fn parse_building(body: &[u8]) -> Option<Building> {
    let mut c = Cursor::new(body);
    if c.u16()? != 2 {
        return None;
    }
    let (_, exemplar) = read_base(&mut c)?;
    let building_type = c.u32()?;
    let lit = c.u8()? != 0;
    let (bbox_min, bbox_max) = (c.vec3()?, c.vec3()?);
    let orientation = c.i8()?;
    let completion = c.f32()?;
    Some(Building {
        exemplar,
        building_type,
        pos: bbox_center_pos(bbox_min, bbox_max),
        bbox_min,
        bbox_max,
        orientation,
        completion,
        lit,
    })
}

pub(crate) fn parse_prop(body: &[u8]) -> Option<Prop> {
    let mut c = Cursor::new(body);
    c.u16()?;
    let (_, exemplar) = read_base(&mut c)?;
    let prop_type = c.u32()?;
    let (bbox_min, bbox_max) = (c.vec3()?, c.vec3()?);
    let orientation = c.i8()?;
    Some(Prop { exemplar, prop_type, pos: bbox_center_pos(bbox_min, bbox_max), bbox_min, bbox_max, orientation })
}

pub(crate) fn parse_flora(body: &[u8]) -> Option<Flora> {
    let mut c = Cursor::new(body);
    if c.u16()? != 3 {
        return None;
    }
    let (_, exemplar) = read_base(&mut c)?;
    let flora_type = c.u32()?;
    let pos = c.vec3()?;
    // Birth date, last seeding date, state byte.
    c.skip(4 + 4 + 1)?;
    let orientation = c.u8()?;
    Some(Flora { exemplar, flora_type, pos, orientation })
}

fn read_vertex(c: &mut Cursor) -> Option<NetVertex> {
    let pos = c.vec3()?;
    let uv = [c.f32()?, c.f32()?];
    let rgba = [c.u8()?, c.u8()?, c.u8()?, c.u8()?];
    Some(NetVertex { pos, uv, rgba })
}

/// Decodes the network base and leaves the cursor at the end of the network record (version 5 and newer).
fn parse_network_into(c: &mut Cursor) -> Option<NetQuad> {
    let ver = c.u16()?;
    if ver < 5 {
        return None;
    }
    let (_, exemplar) = read_base(c)?;
    let flags = c.u8()?;
    let mut rotation = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let mut translation = [0.0; 3];
    let mut scale = 1.0;
    if flags & 4 != 0 {
        for r in &mut rotation {
            *r = c.f32()?;
        }
    }
    if flags & 1 != 0 {
        translation = c.vec3()?;
    }
    if flags & 2 != 0 {
        scale = c.f32()?;
    }
    let vertices = [read_vertex(c)?, read_vertex(c)?, read_vertex(c)?, read_vertex(c)?];
    let piece_id = c.i32()?;
    let variation = c.u8()?;
    let under_texture = c.u32()?;
    let rot_flip = c.u8()?;
    // Edge connection store: version, count, primary type, primary config, then (type, config) per entry.
    if c.u16()? != 2 {
        return None;
    }
    let count = c.u8()? as usize;
    c.skip(1 + 4 + count * 5)?;
    // Add-on parts: texture id and four vertices each.
    let parts = c.u32()? as usize;
    c.skip(parts.checked_mul(4 + 4 * 24)?)?;
    // Bounding box, flags, path id override.
    c.skip(6 * 4 + 4)?;
    let path_override = c.u32()?;
    if path_override != 0 && ver <= 6 {
        c.skip(8)?;
    }
    // Path info reference and demolition cost.
    c.skip(12 + 8)?;
    Some(NetQuad {
        exemplar,
        transform_flags: flags,
        rotation,
        translation,
        scale,
        vertices,
        piece_id,
        variation,
        under_texture,
        rot_flip,
    })
}

pub(crate) fn parse_network(body: &[u8]) -> Option<NetQuad> {
    parse_network_into(&mut Cursor::new(body))
}

pub(crate) fn parse_network_prebuilt(body: &[u8]) -> Option<PrebuiltNet> {
    let mut c = Cursor::new(body);
    let ver = c.u16()?;
    if !(3..=4).contains(&ver) {
        return None;
    }
    let quad = parse_network_into(&mut c)?;
    let model_offset = c.vec3()?;
    if ver < 4 {
        c.skip(24)?;
    }
    let shadow_id = c.u32()?;
    let shadow_rot_flip = c.u8()?;
    let support_model_id = c.u32()?;
    let (mut support_model_value, mut support_model_offset) = (0.0, [0.0; 3]);
    if support_model_id != 0 {
        support_model_value = c.f32()?;
        support_model_offset = c.vec3()?;
    }
    if ver <= 3 {
        c.skip(4)?;
    }
    Some(PrebuiltNet {
        quad,
        model_offset,
        shadow_id,
        shadow_rot_flip,
        support_model_id,
        support_model_value,
        support_model_offset,
    })
}

pub(crate) fn parse_lot_base_texture(body: &[u8]) -> Option<LotBaseTexture> {
    let mut c = Cursor::new(body);
    if c.u16()? != 2 {
        return None;
    }
    let (_, exemplar) = read_base(&mut c)?;
    let (min, max) = (c.vec3()?, c.vec3()?);
    c.skip(1)?;
    let n = c.u32()? as usize;
    let mut texture_ids = Vec::with_capacity(n.min(c.remaining() / 14));
    for _ in 0..n {
        texture_ids.push(c.i32()?);
        c.skip(10)?;
    }
    Some(LotBaseTexture { exemplar, min, max, texture_ids })
}
