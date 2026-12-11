//! `TextureBindingRef` and `TextureBufferInfo` are defined here and re-exported from `av_scene3d::texture_binding`, so the interfaces that take them by type can name them.
//! The factory stays in av_scene3d; a binding reaches it back through [`TextureBindingOwner`].

use std::rc::{Rc, Weak};

/// Buffer info block for an FSH texture, as returned by its buffer-info accessor.
#[derive(Clone, Debug)]
pub struct TextureBufferInfo<'a> {
    /// The number of frames, with one driver texture each.
    pub frames: u32,
    /// Count of mip levels.
    pub levels: u32,
    pub width: u32,
    pub height: u32,
    /// The texture format of the data.
    pub format: u32,
    /// The data type of the data.
    pub data_type: u32,
    /// `frames · levels` pointers into the texel data, frame-major. Each
    /// slice runs from that pointer to the end of the resource (the driver reads
    /// what the level needs).
    pub level_data: Vec<&'a [u8]>,
}

/// The factory a binding points back to, which is notified when the binding's reference count drops to 1.
#[av_derive::fakeable]
pub trait TextureBindingOwner {
    /// Frees this binding through the factory's `free_binding_key`, with `key`
    /// the binding's identity ([`TextureBindingRef::key`]).
    /// Unlike the original game, which re-enters the factory, an owner already
    /// borrowed (the release happens inside one of its own calls) skips the call
    /// instead of re-entering it.
    fn free_binding_key(&self, key: usize);
}

/// The driver textures of a binding, one per frame, read as a slice. The first id is also kept
/// beside the list, so the per-frame sort key (the first texture of a model's first material)
/// is read from the binding itself instead of following one more pointer to the list.
///
/// The list cannot be edited in place: changing it means building a new `TextureIds`, so the
/// kept first id always matches the list.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TextureIds {
    ids: Vec<u32>,
    first: Option<u32>,
}

impl TextureIds {
    /// The list `ids`, with its first id kept beside it.
    pub fn new(ids: Vec<u32>) -> Self {
        let first = ids.first().copied();
        TextureIds { ids, first }
    }
    /// The first id, `None` for an empty list.
    pub fn first(&self) -> Option<u32> {
        self.first
    }
    pub fn as_slice(&self) -> &[u32] {
        &self.ids
    }
}

impl From<Vec<u32>> for TextureIds {
    fn from(ids: Vec<u32>) -> Self {
        Self::new(ids)
    }
}

impl std::ops::Deref for TextureIds {
    type Target = [u32];
    fn deref(&self) -> &[u32] {
        &self.ids
    }
}

impl std::fmt::Debug for TextureIds {
    /// The plain list.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.ids.fmt(f)
    }
}

/// The object behind a binding.
pub struct BindingObj {
    /// One driver texture per frame (the binding record's array).
    pub textures: TextureIds,
    /// The owning factory (`None` for a standalone binding).
    factory: Option<Weak<dyn TextureBindingOwner>>,
}

impl std::fmt::Debug for BindingObj {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BindingObj")
            .field("textures", &self.textures)
            .field("factory", &self.factory.is_some())
            .finish()
    }
}

impl BindingObj {
    /// Takes the texture ids and an optional factory; the reference count starts at zero and is managed by the `Rc`.
    pub fn new(textures: Vec<u32>, factory: Option<Weak<dyn TextureBindingOwner>>) -> Self {
        BindingObj { textures: TextureIds::new(textures), factory }
    }
}

/// A counted reference on a binding: `Clone` is `AddRef`, `Drop` is `Release`.
#[derive(Debug, Clone)]
pub struct TextureBindingRef(Rc<BindingObj>);

impl PartialEq for TextureBindingRef {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl TextureBindingRef {
    /// A handle on an object the factory owns (the factory keeps its own `Rc`).
    pub fn from_obj(obj: Rc<BindingObj>) -> Self {
        TextureBindingRef(obj)
    }
    /// Driver texture of `frame`. Frame 0 is read from the kept first id; a frame past the list
    /// panics.
    pub fn texture(&self, frame: usize) -> u32 {
        let ids = &self.0.textures;
        match ids.first() {
            Some(id) if frame == 0 => id,
            _ => ids[frame],
        }
    }
    pub fn textures(&self) -> &[u32] {
        self.0.textures.as_slice()
    }
    /// A binding with no factory is freed when its last reference goes.
    pub fn standalone(textures: Vec<u32>) -> Self {
        TextureBindingRef(Rc::new(BindingObj::new(textures, None)))
    }
    /// The reference count of the binding: the factory's own reference plus every handle.
    pub fn ref_count(&self) -> usize {
        Rc::strong_count(&self.0)
    }
    /// Adds a reference by incrementing the count. A handle counts as a reference, so this is `clone`.
    pub fn add_ref(&self) -> TextureBindingRef {
        self.clone()
    }
    /// The binding's identity (its address), the factory's key.
    pub fn key(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
}

impl Drop for TextureBindingRef {
    /// When the count drops to 1 and the binding has a factory, asks the factory to free it.
    fn drop(&mut self) {
        if Rc::strong_count(&self.0) == 2
            && let Some(owner) = self.0.factory.as_ref().and_then(Weak::upgrade)
        {
            owner.free_binding_key(self.key());
        }
    }
}

#[cfg(test)]
mod tests;
