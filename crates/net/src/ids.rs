//! Constants for the network command generator and console setup. Each value is verified by `tests/ids.rs`.

/// TCP port passed to `INetSocketAddress(25795, 0)` in `Init()`.
pub const COMMAND_PORT: u16 = 25795;

/// Backlog passed to `StartListen(5)`.
pub const LISTEN_BACKLOG: i32 = 5;

/// Send and receive timeouts (ms) set on every accepted socket
/// (`SetSendTimeout(5000)` / `SetReceiveTimeout(5000)`).
pub const SOCKET_TIMEOUT_MS: u64 = 5000;

/// `DoMessage` only polls the socket when the `Timer` (units = 4, ms)
/// reports `GetElapsedTime() >= 251`.
pub const POLL_INTERVAL_MS: u64 = 251;

/// `Timer` constructed with `Units = 4` (milliseconds).
pub const TIMER_UNITS: i32 = 4;

/// Idle message the generator posts to itself through MessageServer2Interface
/// (`PostIdleMessageToSelf`, `AddNotification(this+8, 196973691)`).
pub const IDLE_MESSAGE_TYPE: u32 = 196973691;

/// Size of the `StandardMessage` allocated for the idle message.
pub const IDLE_MESSAGE_ALLOC_SIZE: usize = 80;

/// Size in bytes of the object allocated during post-frame-work initialisation.
pub const OBJECT_SIZE: usize = 192;

/// interface answers these IIDs with `this`.
pub const IID_IGZUNKNOWN: u32 = 1;
pub const IID_NET_COMMAND_GENERATOR_A: u32 = 733848421; // 0x2BBDA365
pub const IID_NET_COMMAND_GENERATOR_B: u32 = 733848424; // 0x2BBDA368
/// interface answers this IID with the message-target subobject (`this + 8`).
pub const IID_IGZMESSAGETARGET2: u32 = 1159894186; // 0x452294AA

/// MessageServer2Interface as fetched in `Init()`: `GetSystemService(83526747, 1696765127)`.
pub const SID_MESSAGE_SERVER2: u32 = 83526747; // 0x04FA845B
pub const IID_MESSAGE_SERVER2: u32 = 1696765127; // 0x652294C7

/// CommandServerInterface as fetched in `ExecuteCommand()`:
/// `GetSystemService(-342869454, -879745734)`.
pub const SID_COMMAND_SERVER: u32 = 3952097842; // 0xEB903A32 (printed -342869454)
pub const IID_COMMAND_SERVER: u32 = 3415221562; // 0xCB90253A (printed -879745734)
/// Class ID of the command server, created while system services are added.
/// Stored as a `u32` (the signed decimal form is -1952951178).
pub const CLSID_COMMAND_SERVER: u32 = 0x8B985476; // printed -1952951178

/// `ExecuteCommand` returns this when the framework or the command server is missing.
pub const EXECUTE_STATUS_NO_SERVER: i32 = 2;

/// Framework option that turns the console on. `Application` builds it on the stack
/// as `"NetComma" + "ndGenera" + "tor"`.
pub const OPTION_NAME: &str = "NetCommandGenerator";

/// Values accepted after lowercasing (`compare(0, npos, "on", 2)` /
/// `compare(0, npos, "enabled", 7)`).
pub const OPTION_VALUE_ON: &str = "on";
pub const OPTION_VALUE_ENABLED: &str = "enabled";

/// Exact 96-byte header `WriteCommandOutput` copies for the HTTP protocol
/// (`\n` line ends and a `\n\r\n` terminator, as in the binary).
pub const HTTP_RESPONSE_HEADER: &[u8] =
    b"HTTP/1.1 200 OK\nServer: cRZNetCommandGenerator/1.0\nContent-type: text/plain\nConnection: close\n\r\n";

/// Body prefixes appended after the HTTP header.
pub const HTTP_COMMAND_PREFIX: &[u8] = b"Command:\n   ";
pub const HTTP_RESULT_PREFIX: &[u8] = b"Result:\n   ";

/// Header name the command input reader looks for, matched case-insensitively and required to start at index 0.
pub const CONTENT_LENGTH_HEADER: &str = "content-length: ";

/// `"POST"` as the inlined 32-bit compare in `ReadCommandInput` (1414745936 little endian).
pub const POST_MAGIC: u32 = 1414745936;
/// `"HTTP"` as the inlined 32-bit compare (1347703880 little endian), followed by `'/'` (47).
pub const HTTP_MAGIC: u32 = 1347703880;

/// Size in bytes of the stack buffer that line reads pass to the socket read.
pub const READ_CHUNK: usize = 512;
