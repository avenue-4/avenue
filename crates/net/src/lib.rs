//! Networking here is limited to the live part. There is no multiplayer, exchange client or update check.
//! The only networking that runs is the command generator, an off-by-default debug console created during app post-frame initialisation when the option `NetCommandGenerator` is `on` or `enabled`.
//! Socket types are deliberately replaced by `std::net`. The HTTP client, name lookup and ping code are omitted because they are dead code with no callers (see docs/reference/net.md).
//! URL and HTTP message types are omitted because they only served the in-game HTML browser, which was dropped.

pub mod command_generator;
pub mod ids;
pub mod options;

pub use command_generator::{CommandServer, CommunicationProtocol, NetCommandGenerator, QueryTarget};
pub use options::{OptionSource, console_enabled};
