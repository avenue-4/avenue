//! source/coda/cmn: the coda block decoders the mixer allocates through the `CODANew` /
//! `CODADelete` hooks (only the XA float decoder is reachable).

// The decoder module keeps the name of the original source directory.
#[allow(clippy::module_inception)]
pub mod coda;
pub mod eaxadecf;

/// Registers the functions of this directory that the library calls through stored pointers.
pub fn register() {
    crate::dispatch::XA_PACKET.register(eaxadecf::DECODEXAC, eaxadecf::decodexac);
}
