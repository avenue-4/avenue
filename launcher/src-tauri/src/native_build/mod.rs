//! Native mods built on the player's computer from a signed source package.
//!
//! A native mod is published as source, never as a binary. The launcher downloads the signed source package,
//! checks its signature ([`verify`]), unpacks it without trusting any path in it ([`extract`]), checks that it only
//! asks for what the registry allows ([`policy`]), builds it offline with a local Rust toolchain ([`toolchain`],
//! [`job`]) and keeps the library in a content-addressed cache ([`cache`]). The game finds the libraries it may
//! load through an index file in the mods folder ([`index`]).

pub mod cache;
pub mod extract;
pub mod index;
pub mod job;
pub mod policy;
pub mod toolchain;
pub mod verify;

use std::fmt;

use serde::Serialize;

pub use job::{BuildRequest, BuildTicket, CancelToken, NativeBuilds};

/// The Tauri event that carries a [`BuildEvent`].
pub const BUILD_EVENT: &str = "avenue://native-build";
/// The Tauri event that carries a [`toolchain::ToolchainProgress`].
pub const TOOLCHAIN_EVENT: &str = "avenue://toolchain";

/// Where one build is (`NativeBuildProgress` in the frontend), tagged by `phase`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Progress {
    Verifying,
    Extracting,
    Resolving,
    Compiling { done: u32, total: u32, unit: String },
    Linking,
    Promoting,
    Done { library: String, cached: bool },
    Failed { reason: FailReason, log_tail: String },
    Cancelled,
}

impl Progress {
    /// Whether the build ends with this phase.
    pub fn is_final(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Failed { .. } | Self::Cancelled)
    }
}

/// Why a build failed (`BuildFailReason` in the frontend).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    /// The source package does not match its signed listing.
    Signature,
    /// The source asks for something the registry policy does not allow.
    Policy,
    /// No usable Rust toolchain or system linker.
    Toolchain,
    /// The compiler reported errors.
    Compile,
    /// The build ran longer than its time limit.
    Timeout,
    /// Not enough disk space.
    Disk,
    /// Any other file or process error.
    Io,
}

impl fmt::Display for FailReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Signature => "signature",
            Self::Policy => "policy",
            Self::Toolchain => "toolchain",
            Self::Compile => "compile",
            Self::Timeout => "timeout",
            Self::Disk => "disk",
            Self::Io => "io",
        })
    }
}

/// The `avenue://native-build` event.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct BuildEvent {
    pub build_id: u64,
    pub mod_id: String,
    pub version: String,
    pub progress: Progress,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frontend (`launcher/src/types.ts`) switches on these exact shapes.
    #[test]
    fn progress_serializes_as_the_frontend_expects() {
        let json = |p: Progress| serde_json::to_string(&p).unwrap();
        assert_eq!(json(Progress::Verifying), r#"{"phase":"verifying"}"#);
        assert_eq!(
            json(Progress::Compiling { done: 1, total: 3, unit: "hello".into() }),
            r#"{"phase":"compiling","done":1,"total":3,"unit":"hello"}"#
        );
        assert_eq!(
            json(Progress::Done { library: "/x/libhello.dylib".into(), cached: true }),
            r#"{"phase":"done","library":"/x/libhello.dylib","cached":true}"#
        );
        assert_eq!(
            json(Progress::Failed { reason: FailReason::Compile, log_tail: "error".into() }),
            r#"{"phase":"failed","reason":"compile","log_tail":"error"}"#
        );
        assert_eq!(json(Progress::Cancelled), r#"{"phase":"cancelled"}"#);
        for (reason, text) in [
            (FailReason::Signature, "signature"),
            (FailReason::Policy, "policy"),
            (FailReason::Toolchain, "toolchain"),
            (FailReason::Timeout, "timeout"),
            (FailReason::Disk, "disk"),
            (FailReason::Io, "io"),
        ] {
            assert_eq!(serde_json::to_string(&reason).unwrap(), format!("\"{text}\""));
            assert_eq!(reason.to_string(), text);
        }
        let event = BuildEvent { build_id: 7, mod_id: "m".into(), version: "1".into(), progress: Progress::Linking };
        assert_eq!(
            serde_json::to_string(&event).unwrap(),
            r#"{"build_id":7,"mod_id":"m","version":"1","progress":{"phase":"linking"}}"#
        );
    }
}
