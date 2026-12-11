//! A debug console: it listens on TCP, takes **one command per connection**, runs it through the game's command server (the same interpreter as the in-game cheat/console box), writes the result and closes the connection.
//! Everything runs synchronously on the main thread, driven by an idle message the object posts to itself; the socket is polled at most every 251 ms.
//! Two input protocols are understood:
//! * raw line: the first line *is* the command; reply is `result + "\n"`;
//! * HTTP POST: a first line starting with `POST` and containing `HTTP/`, headers until an empty line, then a form body whose text after the first `=` is the command (`+` -> space, `%XX` decoded, trimmed). The reply is a fixed 96-byte header plus `Command:` / `Result:` blocks.
//!   Deliberate deviations:
//! * Binds `127.0.0.1` by default with no authentication; [`NetCommandGenerator::with_bind_address`] allows another interface.
//! * Listens on port 25795 as intended, with the port converted to network byte order.
//! * Implements the intended socket behaviour; the Windows-style address layout and the single-descriptor select are not reproduced.
//! * A receive timeout ends the read. [`SocketReader`] treats it like a peer close and fails all later reads at once, so a silent client costs one 5 s wait. The end-of-input path is otherwise unchanged: a pending header line with no newline is returned repeatedly, and `ReadCommandInput` stops only when its 32-bit line counter reaches `0xFFFFFFFF`.
//! * A failed send ends the write: the first failed write stops output (`write_all`), so a client that disconnects before reading the reply cannot stall the console.
//! * Uses `std::net` defaults: a listen backlog other than 5, and `SO_REUSEADDR`, so binding succeeds even while an old connection on port 25795 is in `TIME_WAIT`.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::time::Duration;

// The poll timer reads the platform clock (framework::clock: virtual in the test kernel).
use framework::clock::Instant;

use crate::ids::*;
use framework::cast::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum CommunicationProtocol {
    None = 0,
    RawLine = 1,
    HttpPost = 2,
}

/// The part of the command server the console uses (identified by [`SID_COMMAND_SERVER`],
/// [`IID_COMMAND_SERVER`]): it executes a command line into a result object and reads the result
/// text back.
///
/// The Rust command interpreter does not exist yet; whoever owns it implements this trait and
/// hands it to [`NetCommandGenerator::set_command_server`].
///
/// The original hands the command over as raw bytes. This trait takes `&str` like the rest of the
/// port's strings, so bytes that are not UTF-8 (e.g. a `%E9` in an HTTP body) reach the interpreter
/// as U+FFFD. The echo in the HTTP reply still uses the raw bytes.
pub trait CommandServer {
    /// Run `command`; return the interpreter's status and the result text.
    fn execute_command(&self, command: &str) -> (i32, String);
}

impl<F: Fn(&str) -> (i32, String)> CommandServer for F {
    fn execute_command(&self, command: &str) -> (i32, String) {
        self(command)
    }
}

/// Result of [`NetCommandGenerator::query_interface`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryTarget {
    /// IIDs 1, 733848421, 733848424 -> `this`.
    This,
    /// IID 1159894186 -> the MessageTarget2Interface subobject at `this + 8`.
    MessageTarget,
}

pub struct NetCommandGenerator {
    /// `f10`
    initialized: bool,
    /// `f14`
    ref_count: u32,
    /// `f18` (listening NetStreamSocket; `Some` == `connectStatus == 3`)
    listener: Option<TcpListener>,
    /// `fa0` (Timer, ms)
    timer: Option<Instant>,
    /// `fb8` stand-in: whether we are subscribed to the idle message.
    subscribed: bool,
    command_server: Option<Box<dyn CommandServer>>,
    bind_address: SocketAddr,
    last_error: Option<io::Error>,
}

impl Default for NetCommandGenerator {
    fn default() -> Self {
        Self::new()
    }
}

impl NetCommandGenerator {
    /// Same as the original constructor, but listening on `127.0.0.1:25795`.
    pub fn new() -> Self {
        Self::with_bind_address(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, COMMAND_PORT)))
    }

    /// Listen somewhere else (tests use port 0; `0.0.0.0` reproduces the
    /// original exposure).
    pub fn with_bind_address(bind_address: SocketAddr) -> Self {
        Self {
            initialized: false,
            ref_count: 0,
            listener: None,
            timer: None,
            subscribed: false,
            command_server: None,
            bind_address,
            last_error: None,
        }
    }

    pub fn set_command_server(&mut self, server: Option<Box<dyn CommandServer>>) {
        self.command_server = server;
    }

    /// On success, calls `AddRef()`, so the caller owns one more reference.
    pub fn query_interface(&mut self, iid: u32) -> Option<QueryTarget> {
        let target = match iid {
            IID_IGZUNKNOWN | IID_NET_COMMAND_GENERATOR_A | IID_NET_COMMAND_GENERATOR_B => QueryTarget::This,
            IID_IGZMESSAGETARGET2 => QueryTarget::MessageTarget,
            _ => return None,
        };
        self.add_ref();
        Some(target)
    }

    pub fn ref_count(&self) -> u32 {
        self.ref_count
    }

    pub fn add_ref(&mut self) -> u32 {
        self.ref_count += 1;
        self.ref_count
    }

    /// Returns the new count; at 0 the original calls `FinalRelease`
    /// (Shutdown + delete), here the caller drops the value.
    pub fn release(&mut self) -> u32 {
        if self.ref_count >= 2 {
            self.ref_count -= 1;
            return self.ref_count;
        }
        self.shutdown();
        self.ref_count = 0;
        0
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// `connectStatus == 3`.
    pub fn is_listening(&self) -> bool {
        self.listener.is_some()
    }

    /// Address `init()` binds (default `127.0.0.1:25795`).
    pub fn bind_address(&self) -> SocketAddr {
        self.bind_address
    }

    /// Address actually bound (useful with port 0).
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.listener.as_ref().and_then(|l| l.local_addr().ok())
    }

    /// Error of the last failed socket call, if any (`SocketError` stand-in).
    pub fn last_error(&self) -> Option<&io::Error> {
        self.last_error.as_ref()
    }

    /// Is this object subscribed to [`IDLE_MESSAGE_TYPE`]?
    pub fn is_subscribed(&self) -> bool {
        self.subscribed
    }

    /// `Init()`. Idempotent. Starts the timer, creates/binds/listens (a
    /// failure there leaves the object alive but deaf, exactly like the
    /// original, which still returns true), subscribes to the idle message.
    pub fn init(&mut self) -> bool {
        if self.initialized {
            return true;
        }
        self.initialized = true;
        self.timer = Some(Instant::now());
        match TcpListener::bind(self.bind_address).and_then(|l| {
            l.set_nonblocking(true)?;
            Ok(l)
        }) {
            Ok(l) => self.listener = Some(l),
            Err(e) => self.last_error = Some(e),
        }
        self.subscribed = true;
        true
    }

    /// `Shutdown()`. Idempotent.
    pub fn shutdown(&mut self) -> bool {
        if !self.initialized {
            return true;
        }
        self.initialized = false;
        self.subscribed = false;
        // StopListen + ShutDownSocket(2) + CloseSocket: dropping the listener closes it.
        self.listener = None;
        true
    }

    /// `DoMessage(Message2*)`. For the idle message: if at least 251 ms
    /// passed, restart the timer and look for a connection. Always returns
    /// true. The original then re-posts the idle message; the host's message
    /// loop must keep delivering [`IDLE_MESSAGE_TYPE`] while
    /// [`is_subscribed`](Self::is_subscribed) is true.
    pub fn do_message(&mut self, msg_type: u32) -> bool {
        if msg_type != IDLE_MESSAGE_TYPE {
            return true;
        }
        let elapsed_ok = self.timer.is_some_and(|t| t.elapsed_ms() >= POLL_INTERVAL_MS);
        if elapsed_ok {
            self.timer = Some(Instant::now());
            self.check_for_commands();
        }
        true
    }

    /// `CheckForCommands()`: accept at most one pending connection, read one
    /// command, execute, answer, close. Returns true if a connection was served.
    pub fn check_for_commands(&mut self) -> bool {
        let Some(listener) = self.listener.as_ref() else {
            return false;
        };
        let stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) => {
                if e.kind() != ErrorKind::WouldBlock {
                    self.last_error = Some(e);
                }
                return false;
            }
        };
        self.serve_connection(&stream);
        true
    }

    fn serve_connection(&mut self, stream: &TcpStream) {
        // Accepted sockets inherit O_NONBLOCK on BSD; the original's are blocking.
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_write_timeout(Some(Duration::from_millis(SOCKET_TIMEOUT_MS)));
        let _ = stream.set_read_timeout(Some(Duration::from_millis(SOCKET_TIMEOUT_MS)));
        let input = read_command_input(&mut SocketReader::new(stream));
        if let Some((command, protocol)) = input {
            let (_status, result) = self.execute_command(&command);
            let reply = build_command_output(&command, result.as_bytes(), protocol);
            let _ = (&*stream).write_all(&reply);
        }
        let _ = stream.shutdown(Shutdown::Both);
    }

    /// `ExecuteCommand(cmd, result&)`: status 2 and empty text if there is no
    /// command server.
    pub fn execute_command(&self, command: &[u8]) -> (i32, String) {
        match &self.command_server {
            None => (EXECUTE_STATUS_NO_SERVER, String::new()),
            Some(server) => server.execute_command(&String::from_utf8_lossy(command)),
        }
    }
}

// ---------------------------------------------------------------------------
// Protocol helpers (pure, unit-tested)
// ---------------------------------------------------------------------------

/// `isspace` in the C locale.
fn c_isspace(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// Trimming removes only spaces and tabs from either end; `\r`, `\n`, `\v` and `\f` are kept.
fn trim_char(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// Trims spaces and tabs from both ends (left, then right).
pub fn trim(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|&c| !trim_char(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|&c| !trim_char(c)).map_or(start, |p| p + 1);
    &s[start..end.max(start)]
}

/// Mac libc `atoi` = `(int)strtol(s, NULL, 10)`: leading C whitespace,
/// optional sign, decimal digits; out of `long` range it saturates to
/// `LONG_MAX`/`LONG_MIN`, then the cast keeps the low 32 bits.
pub fn c_atoi(s: &[u8]) -> i32 {
    let mut i = 0;
    while i < s.len() && c_isspace(s[i]) {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let limit: u128 = if neg { 1 << 63 } else { i64::MAX as u128 };
    let mut acc: u128 = 0;
    let mut overflow = false;
    while i < s.len() && s[i].is_ascii_digit() {
        if !overflow {
            acc = acc * 10 + u128::from(s[i] - b'0');
            overflow = acc > limit;
        }
        i += 1;
    }
    let v: i64 = match (overflow, neg) {
        (true, false) => i64::MAX,
        (true, true) => i64::MIN,
        (false, false) => acc.trunc::<i64>(),
        (false, true) => (acc.trunc::<u64>().cast_signed()).wrapping_neg(),
    };
    v.trunc::<i32>()
}

/// Parses a hex `u32`: skips leading whitespace and an optional `0x`/`0X`, then reads up to 8 hex digits, stopping at the first non-hex byte.
pub fn atou32_hex(s: &[u8]) -> u32 {
    let at = |i: usize| -> u8 { s.get(i).copied().unwrap_or(0) };
    let mut p = 0;
    while c_isspace(at(p)) {
        p += 1;
    }
    // p is the first non-space char.
    let skip = if at(p) == b'0' && (at(p + 1) | 0x20) == b'x' { 2 } else { 0 };
    let mut digits: Vec<u32> = Vec::new();
    let mut k = 0;
    loop {
        let c = at(p + skip + k);
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => break,
        };
        digits.push(u32::from(d));
        k += 1;
        if skip + k >= (skip | 8) {
            break;
        }
    }
    digits.iter().fold(0u32, |acc, &d| acc.wrapping_mul(16).wrapping_add(d))
}

/// Takes everything after the first `=` (or the whole line if there is none), turns `+` into a space and `%XX` into a byte.
/// A `%` with fewer than two bytes after it is dropped along with the byte that follows it.
/// The result is trimmed of spaces and tabs only, so a decoded `%0D`/`%0A` at either end stays.
pub fn decode_http_command_line(input: &[u8]) -> Vec<u8> {
    let len = input.len();
    let mut out = Vec::with_capacity(len);
    let mut i = input.iter().position(|&c| c == b'=').map_or(0, |p| p + 1);
    while i < len {
        let next = match input[i] {
            b'+' => {
                out.push(b' ');
                i
            }
            b'%' => {
                if i + 2 < len {
                    out.push(atou32_hex(&[input[i + 1], input[i + 2]]).trunc::<u8>());
                    i + 2
                } else {
                    i + 1
                }
            }
            c => {
                out.push(c);
                i
            }
        };
        i = next + 1;
    }
    trim(&out).to_vec()
}

/// True if the first line announces the HTTP protocol: the first `"POST"` in
/// the line is at index 0 and `"HTTP/"` appears somewhere in it. Case-sensitive.
pub fn is_http_post_line(line: &[u8]) -> bool {
    line.starts_with(b"POST") && line.windows(5).any(|w| w == b"HTTP/")
}

/// Source of bytes for [`read_line`]. `None` means the read failed: peer closed, error, or timeout.
pub trait ChunkReader {
    fn read_chunk(&mut self, buf: &mut [u8]) -> Option<usize>;
}

/// Reads from a std stream:
/// * data -> `Some(n)`;
/// * peer closed (`recv` = 0) -> `None`, and the reader latches, so every later read fails at once;
/// * timeout (EWOULDBLOCK/EAGAIN) -> `None` and latched like a close. This is the deliberate divergence: latching keeps it to a single 5 s wait;
/// * any other error, including `EINTR` -> `None`, not latched, so the next call retries `recv`.
pub struct SocketReader<R> {
    inner: R,
    closed: bool,
}

impl<R: Read> SocketReader<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, closed: false }
    }

    /// True once the peer closed or a read timed out.
    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

impl<R: Read> ChunkReader for SocketReader<R> {
    fn read_chunk(&mut self, buf: &mut [u8]) -> Option<usize> {
        if self.closed {
            return None;
        }
        match self.inner.read(buf) {
            Ok(0) => {
                self.closed = true;
                None
            }
            Ok(n) => Some(n),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                self.closed = true;
                None
            }
            Err(_) => None,
        }
    }
}

/// `ReadLine(sock, line&, buffer&, maxLen)`.
///
/// Returns the next `\n`-terminated line from `buffer` (one trailing `\r`
/// stripped) and removes it from the buffer. Without a newline: if the
/// buffer already holds `max_len` bytes, returns its first `max_len` bytes
/// (buffer untouched); otherwise reads up to 512 more bytes. When the read
/// fails, returns the whole buffer (untouched) if it is non-empty, else `None`.
pub fn read_line<R: ChunkReader + ?Sized>(sock: &mut R, buffer: &mut Vec<u8>, max_len: u32) -> Option<Vec<u8>> {
    let mut chunk = [0u8; READ_CHUNK];
    loop {
        if let Some(p) = buffer.iter().position(|&c| c == b'\n') {
            let end = if buffer.len() >= 2 && p >= 1 && buffer[p - 1] == b'\r' { p - 1 } else { p };
            let line = buffer[..end].to_vec();
            buffer.drain(..=p);
            return Some(line);
        }
        if buffer.len() as u64 >= u64::from(max_len) {
            return Some(buffer[..max_len as usize].to_vec());
        }
        if let Some(n) = sock.read_chunk(&mut chunk) {
            buffer.extend_from_slice(&chunk[..n]);
        } else {
            if buffer.is_empty() {
                return None;
            }
            return Some(buffer.clone());
        }
    }
}

/// `ReadCommandInput(sock, cmd&, protocol&)`. Returns the command bytes and
/// the protocol, or `None` if a line could not be read.
pub fn read_command_input<R: ChunkReader + ?Sized>(sock: &mut R) -> Option<(Vec<u8>, CommunicationProtocol)> {
    let mut buffer = Vec::new();
    let mut line_index: u32 = 0;
    let mut max_len: u32 = u32::MAX; // -1
    let mut body_index: u32 = u32::MAX; // -1: index of the line after the blank one
    loop {
        let line = read_line(sock, &mut buffer, max_len)?;
        if line_index == 0 && !is_http_post_line(&line) {
            return Some((line, CommunicationProtocol::RawLine));
        }
        if line.is_empty() {
            body_index = line_index.wrapping_add(1);
        } else if line_index < body_index && find_ci(&line, CONTENT_LENGTH_HEADER.as_bytes()) == Some(0) {
            let mut l = line.clone();
            let cut = l.iter().position(|&c| c == b' ').unwrap_or(l.len());
            l.drain(..cut);
            max_len = c_atoi(trim(&l)).cast_unsigned();
        }
        let is_body = line_index == body_index;
        line_index = line_index.wrapping_add(1);
        if is_body {
            return Some((decode_http_command_line(&line), CommunicationProtocol::HttpPost));
        }
    }
}

/// Case-insensitive substring search; returns the byte offset of the first match.
fn find_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w.eq_ignore_ascii_case(needle))
}

/// Bytes `WriteCommandOutput` sends.
pub fn build_command_output(command: &[u8], result: &[u8], protocol: CommunicationProtocol) -> Vec<u8> {
    let mut out = Vec::new();
    if protocol == CommunicationProtocol::HttpPost {
        out.extend_from_slice(HTTP_RESPONSE_HEADER);
        out.extend_from_slice(HTTP_COMMAND_PREFIX);
        out.extend_from_slice(command);
        out.push(b'\n');
        out.extend_from_slice(HTTP_RESULT_PREFIX);
        out.extend_from_slice(result);
        out.push(b'\n');
    } else {
        out.extend_from_slice(result);
        out.push(b'\n');
    }
    out
}

#[cfg(test)]
mod tests;
