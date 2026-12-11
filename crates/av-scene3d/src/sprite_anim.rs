//! 2D sprite animations for animated billboards, one sprite resource per zoom level.

use framework::cast::*;
use persist::SerialRecord;
use persist::dbpf::TGI;

/// `TypeID` (and IID) of `ResSpriteAnim`.
pub const TYPE_SPRITE_ANIM: u32 = 0x29A5_D1EC;
/// `TypeID` of `ResSpriteAnimTable`.
pub const TYPE_SPRITE_ANIM_TABLE: u32 = 0x09AD_CD75;
/// IID of `ResSpriteAnimTableInterface` (also the factory's CLSID).
pub const IID_IS3D_RES_SPRITE_ANIM_TABLE: u32 = 0x69B6_F01C;

/// Pixel width of a viewport cell at each zoom level.
pub const VIEWPORT_CELL_PIXEL_WIDTH: [i32; 5] = [8, 16, 32, 73, 146];

/// The record is 104 bytes with its data stored inline, so dropping it has nothing extra to release and needs no `Drop` impl.
#[derive(Clone, Debug, PartialEq)]
pub struct ResSpriteAnim {
    pub key: TGI,
    /// Five words of the file: frame counts and rates. The fourth word is the rate
    /// that `SetAutoFrameRate` scales by 0.001.
    pub header: [u32; 5],
    /// The sprite instance of each zoom level, made absolute.
    pub sprites: [u32; 5],
    /// Scale of each zoom level's sprite. Unlike the original game, a level the reader never
    /// assigns (a run of zero sprites) is set to 0 here; the original kept whatever its
    /// memory allocation left behind.
    pub scales: [f32; 5],
    pub frame_count: u32,
}

impl ResSpriteAnim {
    /// Starts with all data fields zeroed; the key is set by the resource manager afterwards.
    pub fn empty() -> ResSpriteAnim {
        ResSpriteAnim {
            key: TGI { type_id: 0, group_id: 0, instance_id: 0 },
            header: [0; 5],
            sprites: [0; 5],
            scales: [0.0; 5],
            frame_count: 0,
        }
    }

    /// Answers its own IID with `this`; any other IID is forwarded to the persist-resource base, which answers `PersistResourceInterface` and IID 1.
    /// Every successful answer adds a reference (here the caller clones the `Rc`).
    pub fn query_interface(&self, iid: u32) -> bool {
        matches!(iid, TYPE_SPRITE_ANIM | IID_IGZ_PERSIST_RESOURCE | 1)
    }

    /// Returns the data block that starts at the header (header, sprites, scales, and the word at 0x60); here that is the struct itself.
    pub fn data(&self) -> &ResSpriteAnim {
        self
    }

    /// Creates a new sprite model instance and loads this sprite resource into it.
    /// On success the instance is handed out with a reference added for its animated-model interface, and the result is 1.
    /// On failure the out pointer is set to `None` and the result is 0.
    /// The local reference is released either way; a failed instance is dropped.
    pub fn get_model_instance(
        this: &std::rc::Rc<Self>,
        src: &dyn crate::animated_model::SpriteResourceSource,
    ) -> Option<std::rc::Rc<crate::animated_model::ModelInstanceAnimatedSprite>> {
        let inst = std::rc::Rc::new(crate::animated_model::ModelInstanceAnimatedSprite::new());
        inst.add_ref();
        let ok = inst.load_sprite_resource(Some(this), src);
        if ok {
            inst.add_ref();
        }
        inst.release();
        ok.then_some(inst)
    }

    /// Reads an animation record: after the type tag and five words come five sprite instances, one per zoom.
    /// The first two are ignored and replaced by the record's own instance; any value below the record's instance has the instance added (relative IDs).
    /// Then a word at offset 0x60.
    /// Scales: from zoom 5 down, a zoom whose sprite equals the next higher one's (if nonzero) reuses it scaled by the cell width ratio; when zoom 5 is the record itself, from zoom 1 up every zoom equal to the record takes the last different sprite below it, scaled.
    /// No sprite at all fails.
    pub fn read(key: TGI, bytes: &[u8]) -> Option<ResSpriteAnim> {
        if key.type_id != TYPE_SPRITE_ANIM {
            return None;
        }
        let mut r = SerialRecord::from_data(bytes.to_vec());
        if r.get_u32().ok()? != TYPE_SPRITE_ANIM {
            return None;
        }
        let mut a = ResSpriteAnim { key, header: [0; 5], sprites: [0; 5], scales: [0.0; 5], frame_count: 0 };
        for h in &mut a.header {
            *h = r.get_u32().ok()?;
        }
        let inst = key.instance_id;
        // The result of reading the last word decides success; the values are stored as they are read.
        let mut ok = true;
        let mut z = 0;
        while z < 5 {
            let read = r.get_u32();
            ok = read.is_ok();
            let mut v = if z < 2 { 0 } else { read.unwrap_or(0) };
            if v < inst {
                v = v.wrapping_add(inst);
            }
            a.sprites[z] = v;
            z += 1;
            if !ok {
                break;
            }
        }
        if !ok {
            return None;
        }
        a.frame_count = r.get_u32().ok()?;
        let w = |i: usize| VIEWPORT_CELL_PIXEL_WIDTH[i].to_f32_lossy();
        let (mut cur, mut refz) = (0u32, 0usize);
        for i in (0..5).rev() {
            let v = a.sprites[i];
            if v == cur {
                if cur != 0 {
                    a.scales[i] = w(i) / w(refz);
                }
            } else {
                refz = i;
                cur = v;
                a.scales[i] = 1.0;
            }
        }
        if cur == 0 {
            return None;
        }
        if a.sprites[4] != inst {
            return Some(a);
        }
        let mut prev = 0u32;
        for i in 0..5 {
            let v = a.sprites[i];
            if v == inst {
                if prev != 0 {
                    a.sprites[i] = prev;
                    a.scales[i] = w(i) / w(refz);
                }
            } else {
                refz = i;
                prev = v;
            }
        }
        Some(a)
    }
}

/// `ResSpriteAnimTable`: the record after its `TypeID`, kept raw; `Data()` returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResSpriteAnimTable {
    pub key: TGI,
    pub data: Vec<u8>,
}

impl ResSpriteAnimTable {
    /// Valid when the size after the `TypeID` is `(entries - 1) * 8 + 40`, with `entries` being the word at offset 0x1C (computed as `u32` before widening).
    pub fn read(key: TGI, bytes: &[u8]) -> Option<ResSpriteAnimTable> {
        if key.type_id != TYPE_SPRITE_ANIM_TABLE {
            return None;
        }
        let mut r = SerialRecord::from_data(bytes.to_vec());
        let ty = r.get_u32().ok()?;
        let size = bytes.len().trunc::<u32>();
        if ty != TYPE_SPRITE_ANIM_TABLE || size == 0 {
            return None;
        }
        let n = size.wrapping_sub(4);
        let body = r.get_bytes(n as usize).ok()?;
        let entries = u32::from_le_bytes(body.get(0x1C..0x20)?.try_into().ok()?);
        let expect = u64::from(entries.wrapping_sub(1)) * 8 + 40;
        (expect == u64::from(n)).then_some(ResSpriteAnimTable { key, data: body })
    }

    /// Returns the record stored from offset 0x28.
    pub fn table(&self) -> &[u8] {
        &self.data
    }

    /// The entry count.
    pub fn entries(&self) -> u32 {
        u32::from_le_bytes(self.data[0x1C..0x20].try_into().unwrap())
    }

    /// Answers its own IID with `this`; any other IID is forwarded to the persist-resource base, which answers `PersistResourceInterface` and IID 1.
    /// Every answer adds a reference (here the caller clones the `Rc`).
    pub fn query_interface(&self, iid: u32) -> bool {
        matches!(iid, IID_IS3D_RES_SPRITE_ANIM_TABLE | IID_IGZ_PERSIST_RESOURCE | 1)
    }
}

/// IID of the `PersistResourceInterface` interface, as answered by the persist-resource base.
pub const IID_IGZ_PERSIST_RESOURCE: u32 = 0x456B_8F1D;

impl ResSpriteAnimTable {}

impl Drop for ResSpriteAnimTable {
    /// Nothing to release explicitly: the data is owned and freed along with the struct.
    fn drop(&mut self) {}
}
