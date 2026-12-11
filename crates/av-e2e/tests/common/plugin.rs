//! Tiny hand-made plugin files for the tests that need custom content: binary exemplars packed into a DBPF and
//! written into the user Plugins folder of the run before the game boots (`child::before_boot`).
//!
//! Every exemplar is built here from its properties; no game data is copied.

#![allow(dead_code, reason = "shared helpers; each test file uses only part of them")]

use persist::ResourceKey;

/// The resource type of exemplars.
pub const EXEMPLAR_TYPE: u32 = 0x6534_284a;
/// The exemplar property that names the exemplar (Exemplar Name).
pub const EXEMPLAR_NAME: u32 = 0x0000_0020;
/// The exemplar property that tells what the exemplar describes (Exemplar Type; 2 = a building).
pub const EXEMPLAR_KIND: u32 = 0x0000_0010;

/// One binary property: its id, the variant type (3 a u32, 0x0b a bool, 0x8003 a u32 array, 0x800c a string) after a
/// zero byte, the count for an array, then the values.
fn property(id: u32, db_type: u32, count: Option<usize>, values: &[u8]) -> Vec<u8> {
    let mut b = id.to_le_bytes().to_vec();
    b.push(0);
    b.extend_from_slice(&db_type.to_le_bytes());
    if let Some(n) = count {
        b.extend_from_slice(&u32::try_from(n).expect("count").to_le_bytes());
    }
    b.extend_from_slice(values);
    b
}

/// A u32 property.
pub fn u32_prop(id: u32, value: u32) -> Vec<u8> {
    property(id, 3, None, &value.to_le_bytes())
}

/// A u32 array property.
pub fn u32s_prop(id: u32, values: &[u32]) -> Vec<u8> {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    property(id, 0x8003, Some(values.len()), &bytes)
}

/// A bool property.
pub fn bool_prop(id: u32, value: bool) -> Vec<u8> {
    property(id, 0x0b, None, &[u8::from(value)])
}

/// A string property.
pub fn string_prop(id: u32, value: &str) -> Vec<u8> {
    property(id, 0x800c, Some(value.len()), value.as_bytes())
}

/// A binary exemplar (`EQZB1###`) without a parent cohort, holding `props` in order.
pub fn exemplar(props: &[Vec<u8>]) -> Vec<u8> {
    let mut b = b"EQZB1###".to_vec();
    for v in [0u32, 0, 0, u32::try_from(props.len()).expect("count")] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for p in props {
        b.extend_from_slice(p);
    }
    b
}

/// A DBPF 1.0 with a 7.0 index and one uncompressed record per entry.
pub fn dbpf(entries: &[(ResourceKey, Vec<u8>)]) -> Vec<u8> {
    let u = |n: usize| u32::try_from(n).expect("size");
    let mut body = Vec::new();
    let mut index = Vec::new();
    for (k, data) in entries {
        let off = 96 + u(body.len());
        body.extend_from_slice(data);
        for v in [k.type_id, k.group_id, k.instance_id, off, u(data.len())] {
            index.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut h = vec![0u8; 96];
    h[0..4].copy_from_slice(b"DBPF");
    let mut w = |o: usize, v: u32| h[o..o + 4].copy_from_slice(&v.to_le_bytes());
    w(0x04, 1);
    w(0x20, 7);
    w(0x24, u(entries.len()));
    w(0x28, 96 + u(body.len()));
    w(0x2c, u(index.len()));
    h.extend_from_slice(&body);
    h.extend_from_slice(&index);
    h
}

/// Writes `bytes` as `name` into the user Plugins folder of this run (call before the boot).
pub fn write(name: &str, bytes: &[u8]) {
    let plugins = av_test::user_dirs_root().join(format!("{:010}", std::process::id())).join("Plugins");
    std::fs::create_dir_all(&plugins).expect("Plugins folder");
    std::fs::write(plugins.join(name), bytes).expect("plugin file");
}
