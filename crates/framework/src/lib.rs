pub mod accessor;
/// Named numeric conversions with the exact `as` semantics (`use framework::cast::*;`).
pub mod cast;
pub mod cheat;
/// This exists only in Avenue: the widest city the original game and the engine open, and the one in force.
pub mod city_limits;
pub mod class_registry;
pub mod clipboard;
/// This exists only in Avenue: the one platform clock and the deterministic-mode switch (test
/// kernel, K8).
pub mod clock;
pub mod cmdline;
pub mod collections;
pub mod command;
pub mod complexity;
pub mod concrete_slot;
pub mod date;
pub mod delegate;
pub mod directory;
/// This exists only in Avenue: the mod-agnostic extension points (rule values and decision sites).
pub mod extension;
pub mod file;
pub mod hash;
pub mod ini;
pub mod init_shutdown;
/// Where the game's data lives (AVENUE_GAMEDATA, else the default Steam install of this OS).
pub mod install_dir;
pub mod install_discovery;
pub mod interface;
pub mod language;
/// The Mac libc `rand()` / `srand()`: one process-wide state.
pub mod libc_rand;
pub mod libcxx;
/// This exists only in Avenue: leveled log lines on stderr (`AVENUE_LOG`, `av_info!` and friends).
pub mod log;
pub mod math;
pub mod message;
/// The faithful MessageServer2 (avenue-boot); `message` is the older stand-in.
pub mod message2;
pub mod message_queue2;
pub mod object;
/// The operating-system queries, one file per OS (macOS, other Unixes, Windows).
pub mod os;
pub mod path;
/// This exists only in Avenue: named phase timers for the frame log (`AVENUE_FRAME_LOG`).
pub mod perf;
/// This exists only in Avenue: the release a run behaves like, Mac (the reference) or Win32 parity
/// (`--win32-parity`, `AVENUE_WIN32_PARITY=1`).
pub mod platform_mode;
pub mod random;
pub mod refcount;
pub mod refpack;
pub mod registry;
pub mod stream;
pub mod string;
pub mod system_service;
pub mod threading;
/// This exists only in Avenue: the data job pool and `AVENUE_THREADS`.
pub mod threads;
pub mod time;
pub mod vanilla;
pub mod variant;
/// Version (GetSystemMemory).
pub mod version;
/// The x86 float-to-integer conversions (cvttss2si, cvttsd2si) with the original's overflow result.
pub mod x86;
pub mod x86_libm;
pub mod xglobal;

pub use cheat::CheatCodeManager;
pub use class_registry::ClsId;
pub use clipboard::ClipboardManager;
pub use command::{CommandParameterSet, CommandServerImpl};
pub use hash::{crc24, crc32, hash_string};
pub use language::LanguageManager;
pub use message::{Message2, Message2Standard, MessageServer2, MessageTarget2Interface};
pub use object::{DynObj, Object};
pub use string::EngineString;
pub use system_service::{SystemService, SystemServiceInterface};
pub use variant::VariantValue;
pub mod landfill_zone;
pub mod rgb_color_converter;
mod thread_state;
