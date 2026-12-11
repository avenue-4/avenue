//! Wasm mods that ship inside the game (the official mods). They are not linked in: the game carries each one's
//! `mod.wasm`, its `mod.toml` and the SHA-256 of the wasm pinned when the game was built, and every load checks the
//! bytes against that hash before anything compiles them. A mod whose bytes changed is refused, never run, so a
//! bundled mod is trusted without asking the player only because it is exactly the one that was built.

use sha2::{Digest, Sha256};

use crate::error::ManifestError;
use crate::manifest::{Manifest, ModKind};

/// One wasm mod the game ships.
#[derive(Clone, Debug)]
pub struct BundledMod {
    pub id: String,
    pub version: String,
    pub wasm_bytes: Vec<u8>,
    /// The SHA-256 of `wasm_bytes` as pinned at build time: 64 lowercase hex digits.
    pub expected_sha256: String,
    pub manifest_toml: String,
}

/// Why a bundled mod is refused.
#[derive(Debug, thiserror::Error)]
pub enum BundledError {
    #[error("the pinned hash of the bundled mod {id} is not 64 lowercase hex digits")]
    BadPin { id: String },
    #[error("the bundled mod {id} does not match its pinned hash (expected {expected}, found {found})")]
    Tampered { id: String, expected: String, found: String },
    #[error("the manifest of the bundled mod {id} does not parse: {source}")]
    Manifest {
        id: String,
        #[source]
        source: ManifestError,
    },
    #[error("the bundled mod {id}'s manifest says {field} {found:?}, not {expected:?}")]
    Mismatch { id: String, field: &'static str, expected: String, found: String },
}

/// The SHA-256 of `bytes`, as 64 lowercase hex digits.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Checks a bundled mod's wasm against its pinned hash.
///
/// # Errors
/// [`BundledError::BadPin`] for a pin that is not a hash, [`BundledError::Tampered`] when the bytes differ.
pub fn verify_bundled_sha256(bundled: &BundledMod) -> Result<(), BundledError> {
    let pin = &bundled.expected_sha256;
    if pin.len() != 64 || !pin.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(BundledError::BadPin { id: bundled.id.clone() });
    }
    let found = sha256_hex(&bundled.wasm_bytes);
    if found != *pin {
        return Err(BundledError::Tampered { id: bundled.id.clone(), expected: pin.clone(), found });
    }
    Ok(())
}

impl BundledMod {
    /// The mod's manifest, once its bytes match the pin and the manifest names this mod, at this version, as a
    /// wasm mod.
    ///
    /// # Errors
    /// The first check that fails.
    pub fn verified_manifest(&self) -> Result<Manifest, BundledError> {
        verify_bundled_sha256(self)?;
        let manifest = Manifest::parse(&self.manifest_toml)
            .map_err(|source| BundledError::Manifest { id: self.id.clone(), source })?;
        let mismatch = |field, expected: &str, found: String| BundledError::Mismatch {
            id: self.id.clone(),
            field,
            expected: expected.to_owned(),
            found,
        };
        if manifest.id.as_str() != self.id {
            return Err(mismatch("id", &self.id, manifest.id.as_str().to_owned()));
        }
        if manifest.version.to_string() != self.version {
            return Err(mismatch("version", &self.version, manifest.version.to_string()));
        }
        if manifest.kind != ModKind::Wasm {
            return Err(mismatch("kind", "wasm", format!("{:?}", manifest.kind).to_lowercase()));
        }
        Ok(manifest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled() -> BundledMod {
        let wasm = b"\0asm\x01\0\0\0".to_vec();
        BundledMod {
            id: "sample_a".to_owned(),
            version: "1.2.0".to_owned(),
            expected_sha256: sha256_hex(&wasm),
            wasm_bytes: wasm,
            manifest_toml:
                "id = \"sample_a\"\nname = \"Sample A\"\nversion = \"1.2.0\"\napi = \"1.0\"\nkind = \"wasm\"\n"
                    .to_owned(),
        }
    }

    /// Behaviour: a bundled mod whose bytes hash to its pin passes and gives its manifest; one changed byte, a
    /// malformed pin, or a manifest naming another id, version or kind is refused.
    #[test]
    fn bundled_mod_verifies_sha256_and_rejects_tampering() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "the SHA-256 test vector"
        );
        let good = bundled();
        assert!(verify_bundled_sha256(&good).is_ok());
        let manifest = good.verified_manifest().expect("verified");
        assert_eq!(manifest.id.as_str(), "sample_a");

        let mut tampered = bundled();
        tampered.wasm_bytes[4] ^= 1;
        assert!(matches!(verify_bundled_sha256(&tampered), Err(BundledError::Tampered { .. })));
        assert!(matches!(tampered.verified_manifest(), Err(BundledError::Tampered { .. })));
        let mut longer = bundled();
        longer.wasm_bytes.push(0);
        assert!(matches!(verify_bundled_sha256(&longer), Err(BundledError::Tampered { .. })));

        for pin in [String::new(), "AB".repeat(32), "0".repeat(63), format!("{}g", "0".repeat(63))] {
            let mut bad = bundled();
            bad.expected_sha256 = pin;
            assert!(matches!(verify_bundled_sha256(&bad), Err(BundledError::BadPin { .. })));
        }

        let mut other_version = bundled();
        other_version.version = "1.3.0".to_owned();
        assert!(matches!(other_version.verified_manifest(), Err(BundledError::Mismatch { field: "version", .. })));
        let mut other_id = bundled();
        other_id.id = "sample_b".to_owned();
        assert!(matches!(other_id.verified_manifest(), Err(BundledError::Mismatch { field: "id", .. })));
        let mut content = bundled();
        content.manifest_toml = content.manifest_toml.replace("kind = \"wasm\"", "kind = \"content\"");
        assert!(matches!(content.verified_manifest(), Err(BundledError::Mismatch { field: "kind", .. })));
        let mut broken = bundled();
        broken.manifest_toml = "id = ".to_owned();
        assert!(matches!(broken.verified_manifest(), Err(BundledError::Manifest { .. })));
    }
}
