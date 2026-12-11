//! Signature checks for native source packages (and the signed-message format shared with the registry).
//!
//! The registry signs a short text message that names the package by its SHA-256, never the file itself. The
//! launcher rebuilds the exact same bytes from the listing, checks the Ed25519 signature against a public key
//! compiled into the launcher, then hashes the downloaded file and compares it with the signed digest.
//!
//! The keys come from `AVENUE_MOD_PUBKEYS` at build time (`"keyid:hex64[,keyid:hex64]"`). Without it, and without
//! the `test-keys` feature, there is no key at all and every check fails closed: no native mod can be built.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The signing keys given at build time, `"keyid:hex64[,keyid:hex64]"`.
const MOD_PUBKEYS: Option<&str> = option_env!("AVENUE_MOD_PUBKEYS");

/// The public key of the fixed test seed (`[7; 32]`), named by its key id. Only compiled in with `test-keys`.
pub const TEST_PUBKEYS: &str = "fe812c12f3ab4ce6:ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";

/// The first line of a signed source-package message.
pub const SOURCE_DOMAIN: &str = "avenue-mod-source";
/// The first line of a signed content-package (`.citymod`) message.
pub const PACKAGE_DOMAIN: &str = "avenue-mod-package";
/// The message format both domains share.
pub const MESSAGE_FORMAT: u32 = 1;
/// The largest source package the launcher accepts.
pub const MAX_SOURCE_BYTES: u64 = 64 << 20;

/// How much the registry vouches for a native source.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    /// An Avenue mod.
    Official,
    /// A third-party mod the registry owner reviewed.
    #[default]
    Reviewed,
}

/// The registry's description of one native source package (`mod_detail` → `versions[].source`, plus the mod id
/// and version it belongs to).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SourceListing {
    pub id: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub signature: String,
    pub signing_key_id: String,
    pub commit: String,
    pub repo_url: String,
    pub repo_path: String,
    pub tree_sha256: String,
    pub abi: u32,
    pub toolchain_min: String,
    pub trust: Trust,
    pub dependencies: u32,
    pub build_scripts: u32,
    pub proc_macros: u32,
}

/// A source package whose bytes match a listing signed by a known key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedSource {
    pub path: PathBuf,
    pub listing: SourceListing,
    pub key_id: String,
}

/// Why a signature check refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VerifyError {
    /// The launcher has no signing key compiled in.
    NoKeys,
    /// The listing names a key the launcher does not know.
    UnknownKey { id: String },
    /// A listing field cannot be part of a signed message.
    BadListing(String),
    /// The signature does not match the message.
    BadSignature,
    /// The file is not the one the listing signed.
    Digest { expected: String, found: String },
    /// The file is larger than [`MAX_SOURCE_BYTES`].
    TooLarge,
    /// The file could not be read.
    Io(String),
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoKeys => write!(f, "this launcher has no mod signing key, so it cannot trust any native source"),
            Self::UnknownKey { id } => write!(f, "the source is signed with an unknown key {id:?}"),
            Self::BadListing(why) => write!(f, "the source listing is malformed: {why}"),
            Self::BadSignature => write!(f, "the source signature does not match"),
            Self::Digest { expected, found } => {
                write!(f, "the downloaded source has SHA-256 {found}, the signed listing says {expected}")
            }
            Self::TooLarge => write!(f, "the source package is larger than {} MiB", MAX_SOURCE_BYTES >> 20),
            Self::Io(e) => write!(f, "the source package could not be read: {e}"),
        }
    }
}

impl std::error::Error for VerifyError {}

/// The public keys the launcher trusts, by key id.
#[derive(Clone, Debug, Default)]
pub struct KeyRing {
    keys: Vec<(String, VerifyingKey)>,
}

impl KeyRing {
    /// No key: every check fails closed.
    pub fn empty() -> Self {
        Self::default()
    }

    /// The keys compiled into this launcher.
    pub fn baked() -> Self {
        Self::from_baked(MOD_PUBKEYS, cfg!(feature = "test-keys"))
    }

    /// The keys a launcher built with `env` as `AVENUE_MOD_PUBKEYS` (and `test_keys` as the feature) trusts. A
    /// malformed list trusts nothing.
    fn from_baked(env: Option<&str>, test_keys: bool) -> Self {
        let spec = if test_keys { Some(TEST_PUBKEYS) } else { env };
        spec.and_then(|s| Self::parse(s).ok()).unwrap_or_default()
    }

    /// Parses `"keyid:hex64[,keyid:hex64]"`. Each key id must be the key's own id ([`key_id`]).
    pub fn parse(spec: &str) -> Result<Self, VerifyError> {
        let mut keys = Vec::new();
        for item in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let bad = |why: &str| VerifyError::BadListing(format!("signing key {item:?}: {why}"));
            let (id, public_hex) = item.split_once(':').ok_or_else(|| bad("expected keyid:hex"))?;
            let bytes: [u8; 32] = hex::decode(public_hex)
                .ok()
                .and_then(|b| b.try_into().ok())
                .ok_or_else(|| bad("the key is not 64 hex digits"))?;
            if key_id(&bytes) != id {
                return Err(bad("the key id is not the key's id"));
            }
            let key = VerifyingKey::from_bytes(&bytes).map_err(|_| bad("not an Ed25519 public key"))?;
            keys.push((id.to_owned(), key));
        }
        Ok(Self { keys })
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn get(&self, id: &str) -> Option<&VerifyingKey> {
        self.keys.iter().find(|(k, _)| k == id).map(|(_, key)| key)
    }
}

/// The id of a public key: the first 16 hex digits of its SHA-256.
pub fn key_id(public_key: &[u8; 32]) -> String {
    hex::encode(Sha256::digest(public_key))[..16].to_owned()
}

fn is_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// One `name=value` line of a signed message; a value that could end the line or start another is refused.
fn line(out: &mut String, name: &str, value: &str) -> Result<(), VerifyError> {
    if value.is_empty() || value.contains(['\n', '\r', '=']) || value.chars().any(char::is_control) {
        return Err(VerifyError::BadListing(format!("{name} {value:?} cannot be signed")));
    }
    out.push_str(name);
    out.push('=');
    out.push_str(value);
    out.push('\n');
    Ok(())
}

fn hex_line(out: &mut String, name: &str, value: &str, len: usize) -> Result<(), VerifyError> {
    if !is_hex(value, len) {
        return Err(VerifyError::BadListing(format!("{name} must be {len} lowercase hex digits")));
    }
    line(out, name, value)
}

/// The bytes the registry signs for a source package.
pub fn source_message(l: &SourceListing) -> Result<Vec<u8>, VerifyError> {
    let mut out = format!("{SOURCE_DOMAIN}\nformat={MESSAGE_FORMAT}\n");
    line(&mut out, "id", &l.id)?;
    line(&mut out, "version", &l.version)?;
    hex_line(&mut out, "sha256", &l.sha256, 64)?;
    hex_line(&mut out, "commit", &l.commit, 40)?;
    hex_line(&mut out, "tree_sha256", &l.tree_sha256, 64)?;
    line(&mut out, "abi", &l.abi.to_string())?;
    Ok(out.into_bytes())
}

/// The bytes the registry signs for a content package (`kind` is `wasm`, `content`, …).
pub fn package_message(kind: &str, id: &str, version: &str, sha256: &str) -> Result<Vec<u8>, VerifyError> {
    let mut out = format!("{PACKAGE_DOMAIN}\nformat={MESSAGE_FORMAT}\n");
    line(&mut out, "kind", kind)?;
    line(&mut out, "id", id)?;
    line(&mut out, "version", version)?;
    hex_line(&mut out, "sha256", sha256, 64)?;
    Ok(out.into_bytes())
}

/// Checks `signature_hex` over `message` with the key `key_id` of `keys`.
pub fn verify_message(keys: &KeyRing, key_id: &str, message: &[u8], signature_hex: &str) -> Result<(), VerifyError> {
    if keys.is_empty() {
        return Err(VerifyError::NoKeys);
    }
    let key = keys.get(key_id).ok_or_else(|| VerifyError::UnknownKey { id: key_id.to_owned() })?;
    let bytes: [u8; 64] =
        hex::decode(signature_hex.trim()).ok().and_then(|b| b.try_into().ok()).ok_or(VerifyError::BadSignature)?;
    key.verify_strict(message, &Signature::from_bytes(&bytes)).map_err(|_| VerifyError::BadSignature)
}

/// The SHA-256 of a file, streamed, refusing files over `max` bytes.
pub fn file_sha256(path: &Path, max: u64) -> Result<String, VerifyError> {
    let file = File::open(path).map_err(|e| VerifyError::Io(e.to_string()))?;
    let mut reader = file.take(max + 1);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(VerifyError::Io(e.to_string())),
        };
        total += n as u64;
        if total > max {
            return Err(VerifyError::TooLarge);
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Checks that `file` is the source package `l` describes, signed by a key in `keys`.
pub fn verify_source(file: &Path, l: &SourceListing, keys: &KeyRing) -> Result<VerifiedSource, VerifyError> {
    // The listing is checked first: an unsigned or forged listing never gets as far as reading the file.
    verify_message(keys, &l.signing_key_id, &source_message(l)?, &l.signature)?;
    let found = file_sha256(file, MAX_SOURCE_BYTES)?;
    if found != l.sha256 {
        return Err(VerifyError::Digest { expected: l.sha256.clone(), found });
    }
    Ok(VerifiedSource { path: file.to_path_buf(), listing: l.clone(), key_id: l.signing_key_id.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    /// The fixed seed the registry's own test vector uses.
    fn test_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-nb-verify-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn vector_listing() -> SourceListing {
        SourceListing {
            id: "hello_native".into(),
            version: "0.1.0".into(),
            sha256: "ab".repeat(32),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            tree_sha256: "cd".repeat(32),
            abi: 1,
            ..SourceListing::default()
        }
    }

    /// A package file with `bytes`, and a listing for it signed by `key`.
    fn signed_package(dir: &Path, bytes: &[u8], key: &SigningKey) -> (PathBuf, SourceListing) {
        let path = dir.join("pkg.tar.gz");
        std::fs::write(&path, bytes).unwrap();
        let mut l = vector_listing();
        l.sha256 = hex::encode(Sha256::digest(bytes));
        l.signing_key_id = key_id(key.verifying_key().as_bytes());
        l.signature = hex::encode(key.sign(&source_message(&l).unwrap()).to_bytes());
        (path, l)
    }

    fn ring(key: &SigningKey) -> KeyRing {
        let public = key.verifying_key();
        KeyRing::parse(&format!("{}:{}", key_id(public.as_bytes()), hex::encode(public.as_bytes()))).unwrap()
    }

    /// The registry (`app/signing.py`) and the launcher must agree on every byte of the signed messages: the
    /// expected bytes and signatures below were produced by Python's `cryptography` package, the library the
    /// registry signs with, from the same seed.
    #[test]
    fn the_site_signature_vector_verifies() {
        let key = test_key();
        assert_eq!(hex::encode(key.verifying_key().as_bytes()), TEST_PUBKEYS.split_once(':').unwrap().1);
        assert_eq!(key_id(key.verifying_key().as_bytes()), "fe812c12f3ab4ce6");
        assert_eq!(TEST_PUBKEYS.split_once(':').unwrap().0, "fe812c12f3ab4ce6");

        let source = source_message(&vector_listing()).unwrap();
        let expected_source = format!(
            "avenue-mod-source\nformat=1\nid=hello_native\nversion=0.1.0\nsha256={}\n\
             commit=0123456789abcdef0123456789abcdef01234567\ntree_sha256={}\nabi=1\n",
            "ab".repeat(32),
            "cd".repeat(32)
        );
        assert_eq!(String::from_utf8(source.clone()).unwrap(), expected_source);
        let source_sig = "ad69c4ccae8ffc55531e555bbbc84f180a1c7bd97d280124cb8aad0b291458a8\
                          7b82f393e9579a091283272b0c7cc1974c65f0b4ef4269e54d64e33522daf302";
        assert_eq!(hex::encode(key.sign(&source).to_bytes()), source_sig);

        let package = package_message("wasm", "hello_native", "0.1.0", &"ef".repeat(32)).unwrap();
        let expected_package = format!(
            "avenue-mod-package\nformat=1\nkind=wasm\nid=hello_native\nversion=0.1.0\nsha256={}\n",
            "ef".repeat(32)
        );
        assert_eq!(String::from_utf8(package.clone()).unwrap(), expected_package);
        let package_sig = "86142d3142a8907ffce4ed3c6af22157c16bd2539dbbcbd5879a96d5b472e2fd\
                           6196c136b2d8a503e4975cdf8a3af26455dbb0998b458e241872c42940735305";
        assert_eq!(hex::encode(key.sign(&package).to_bytes()), package_sig);

        let keys = KeyRing::parse(TEST_PUBKEYS).unwrap();
        verify_message(&keys, "fe812c12f3ab4ce6", &source, source_sig).unwrap();
        verify_message(&keys, "fe812c12f3ab4ce6", &package, package_sig).unwrap();
        assert_eq!(
            verify_message(&keys, "fe812c12f3ab4ce6", &package, source_sig),
            Err(VerifyError::BadSignature),
            "a signature over one message does not verify another"
        );

        // A whole package signed the registry's way verifies end to end.
        let dir = scratch("vector");
        let (file, listing) = signed_package(&dir, b"a source package", &key);
        let verified = verify_source(&file, &listing, &keys).unwrap();
        assert_eq!(verified.key_id, "fe812c12f3ab4ce6");
        assert_eq!(verified.path, file);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_listing_value_that_could_forge_a_line_is_refused() {
        for (field, value) in [("id", "a\nsha256=x"), ("version", "1=2"), ("id", "a\rb"), ("version", "")] {
            let mut l = vector_listing();
            match field {
                "id" => l.id = value.into(),
                _ => l.version = value.into(),
            }
            assert!(matches!(source_message(&l), Err(VerifyError::BadListing(_))), "{field}={value:?}");
        }
        let mut l = vector_listing();
        l.sha256 = "AB".repeat(32);
        assert!(matches!(source_message(&l), Err(VerifyError::BadListing(_))), "hex must be lowercase");
        let mut l = vector_listing();
        l.commit = "0123".into();
        assert!(matches!(source_message(&l), Err(VerifyError::BadListing(_))), "a commit is 40 hex digits");
        assert!(matches!(package_message("wasm", "a", "1", "zz"), Err(VerifyError::BadListing(_))));
    }

    #[test]
    fn a_tampered_source_is_refused() {
        let key = test_key();
        let keys = ring(&key);
        let dir = scratch("tampered");
        let (file, listing) = signed_package(&dir, b"the reviewed source", &key);
        verify_source(&file, &listing, &keys).expect("the untouched package verifies");

        // One byte of the file changed after signing.
        std::fs::write(&file, b"the reviewed sourcE").unwrap();
        match verify_source(&file, &listing, &keys) {
            Err(VerifyError::Digest { expected, found }) => {
                assert_eq!(expected, listing.sha256);
                assert_ne!(found, listing.sha256);
            }
            other => panic!("a changed file must be refused by its digest, got {other:?}"),
        }

        // The file matches but the listing was edited after signing (another commit), or the signature edited.
        std::fs::write(&file, b"the reviewed source").unwrap();
        let mut moved = listing.clone();
        moved.commit = "f".repeat(40);
        assert_eq!(verify_source(&file, &moved, &keys), Err(VerifyError::BadSignature));
        let mut forged = listing.clone();
        forged.signature = format!("{}00", &listing.signature[..126]);
        assert_eq!(verify_source(&file, &forged, &keys), Err(VerifyError::BadSignature));
        let mut short = listing.clone();
        short.signature = "abcd".into();
        assert_eq!(verify_source(&file, &short, &keys), Err(VerifyError::BadSignature));

        // A package over the size cap is refused before it is trusted.
        let big = dir.join("big");
        std::fs::write(&big, vec![0u8; 1024]).unwrap();
        assert_eq!(file_sha256(&big, 1023), Err(VerifyError::TooLarge));
        assert!(file_sha256(&big, 1024).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unknown_key_id_fails_closed() {
        let key = test_key();
        let other = SigningKey::from_bytes(&[9u8; 32]);
        let dir = scratch("unknown");
        let (file, listing) = signed_package(&dir, b"source", &key);

        // Signed by a key the launcher does not have.
        assert_eq!(
            verify_source(&file, &listing, &ring(&other)),
            Err(VerifyError::UnknownKey { id: listing.signing_key_id.clone() })
        );
        // The right key id but the signature was made by another key.
        let mut impostor = listing.clone();
        impostor.signature = hex::encode(other.sign(&source_message(&listing).unwrap()).to_bytes());
        assert_eq!(verify_source(&file, &impostor, &ring(&key)), Err(VerifyError::BadSignature));

        // No key compiled in: refused even though the package and signature are fine.
        let none = KeyRing::from_baked(None, false);
        assert!(none.is_empty(), "no AVENUE_MOD_PUBKEYS and no test-keys feature means no key");
        assert_eq!(verify_source(&file, &listing, &none), Err(VerifyError::NoKeys));
        assert_eq!(verify_source(&file, &listing, &KeyRing::empty()), Err(VerifyError::NoKeys));

        // A malformed or lying key list trusts nothing.
        assert!(KeyRing::from_baked(Some("not a key"), false).is_empty());
        let public = hex::encode(key.verifying_key().as_bytes());
        assert!(KeyRing::parse(&format!("0000000000000000:{public}")).is_err(), "the id must be the key's id");
        assert!(KeyRing::parse("fe812c12f3ab4ce6:abcd").is_err());

        // The compiled-in list and the test feature are read the documented way.
        assert_eq!(KeyRing::from_baked(None, true).keys.len(), 1);
        let baked = KeyRing::from_baked(Some(&format!("fe812c12f3ab4ce6:{public}")), false);
        assert!(baked.get("fe812c12f3ab4ce6").is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
