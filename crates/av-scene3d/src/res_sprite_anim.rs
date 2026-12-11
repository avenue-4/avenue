//! Factory for sprite animation resources and their tables. The readers are [`ResSpriteAnim::read`] for animations and [`ResSpriteAnimTable::read`] for tables.

use std::rc::Rc;

use persist::dbpf::TGI;

use crate::sprite_anim::{
    IID_IGZ_PERSIST_RESOURCE, IID_IS3D_RES_SPRITE_ANIM_TABLE, ResSpriteAnim, ResSpriteAnimTable, TYPE_SPRITE_ANIM,
    TYPE_SPRITE_ANIM_TABLE,
};

/// What `CreateInstance` hands out: one of the two resource classes.
#[derive(Clone, Debug)]
pub enum SpriteAnimResource {
    Anim(Rc<ResSpriteAnim>),
    Table(Rc<ResSpriteAnimTable>),
}

/// `ResSpriteAnimFactory`: no state beyond the persistent resource factory base, which holds
/// a reference count and a critical section.
#[derive(Debug, Default)]
pub struct ResSpriteAnimFactory;

impl ResSpriteAnimFactory {
    /// Constructs the factory.
    pub fn new() -> Self {
        ResSpriteAnimFactory
    }

    /// Creates a new resource for the requested type. The animation type yields a new animation. The table type yields a new table with its secondary link left null. If the requested interface is the factory's own, the result is returned with a reference added on the base. Otherwise it is obtained through the base persist-resource query-interface, and if that query fails the new object is deleted. Any other type, or any failure, clears the output and returns false.
    pub fn create_instance(&self, type_id: u32, iid: u32) -> Option<SpriteAnimResource> {
        let base_qi = |iid: u32| iid == IID_IGZ_PERSIST_RESOURCE || iid == 1;
        if type_id == TYPE_SPRITE_ANIM {
            let a = Rc::new(ResSpriteAnim::empty());
            if iid == TYPE_SPRITE_ANIM || base_qi(iid) {
                return Some(SpriteAnimResource::Anim(a));
            }
            return None;
        }
        if type_id == TYPE_SPRITE_ANIM_TABLE {
            let t =
                Rc::new(ResSpriteAnimTable { key: TGI { type_id: 0, group_id: 0, instance_id: 0 }, data: Vec::new() });
            if iid == IID_IS3D_RES_SPRITE_ANIM_TABLE || base_qi(iid) {
                return Some(SpriteAnimResource::Table(t));
            }
        }
        None
    }

    /// Reads the resource according to its type: animations and tables go to their respective readers, and any other type yields false. The read goes into a new object built from the record's key. `None` means the reader returned false.
    pub fn serial_read(&self, key: TGI, bytes: &[u8]) -> Option<SpriteAnimResource> {
        match key.type_id {
            TYPE_SPRITE_ANIM => ResSpriteAnim::read(key, bytes).map(|a| SpriteAnimResource::Anim(Rc::new(a))),
            TYPE_SPRITE_ANIM_TABLE => {
                ResSpriteAnimTable::read(key, bytes).map(|t| SpriteAnimResource::Table(Rc::new(t)))
            }
            _ => None,
        }
    }

    /// Writing is not supported; always returns false.
    pub fn serial_write(&self, _res: &SpriteAnimResource) -> bool {
        false
    }
}

impl Drop for ResSpriteAnimFactory {
    /// Nothing to release here.
    fn drop(&mut self) {}
}

#[cfg(test)]
mod tests;
