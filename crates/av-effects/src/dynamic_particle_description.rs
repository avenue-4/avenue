//! Re-exports the shared record type under this module's name. The record itself is defined in `av_iface` as `DynamicParticleDescriptionData`, which the parser and the dynamic particle effect both use; this module only names the class and its functions.

pub use av_iface::DynamicParticleDescriptionData as DynamicParticleDescription;

/// Creates a description with a reference count of zero, a zeroed leading field, an empty string, a default scale of 1.0, zeroed trailing scalar fields, and an empty vector.
pub fn new() -> DynamicParticleDescription {
    DynamicParticleDescription::new()
}

/// Copies every field from `src` into this description: the leading field, the string, the vector (skipped when assigning a value to itself), then the trailing scalar fields. The reference counter is left unchanged.
pub fn assign<'a>(
    dst: &'a mut DynamicParticleDescription,
    src: &DynamicParticleDescription,
) -> &'a mut DynamicParticleDescription {
    dst.operator_assign(src)
}

/// Releases the description's string and vector. Rust's automatic drop of `String` and `Vec` performs this cleanup, so nothing extra is needed.
pub fn destroy(d: DynamicParticleDescription) {
    drop(d);
}
