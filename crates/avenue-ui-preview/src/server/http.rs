//! A small, bounded HTTP/1.1 reader and writer for the preview's local API.
//!
//! One request per connection (`Connection: close`). Every part of a request is read against a cap, so a client that
//! sends too much, or nothing at all, costs a bounded amount of memory and time:
//!
//! | Limit | Value | Answer |
//! |---|---|---|
//! | request line | [`MAX_REQUEST_LINE`] | 414 |
//! | header bytes / lines | [`MAX_HEADER_BYTES`] / [`MAX_HEADERS`] | 431 |
//! | body | [`MAX_BODY`]; `Content-Length` required on POST | 413 / 411 |
//! | `Transfer-Encoding` | refused | 501 |
//! | methods | GET and POST | 405 |
//! | POST `Content-Type` | `application/json` | 415 |
//! | `Host` | `127.0.0.1`, `localhost`, `[::1]` or the `--host` address, with the bound port | 421 |
//! | `Origin`, when sent | `http://<Host>` | 403 |
//! | silence / whole request | [`READ_TIMEOUT`] per read / [`REQUEST_DEADLINE`] | closed |
//!
//! The `Host` check stops DNS rebinding (a web page whose name was pointed at 127.0.0.1); the `Origin` check stops a
//! page of another site from posting into the API. No answer ever carries a CORS header.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// The longest request line read, in bytes.
pub const MAX_REQUEST_LINE: usize = 8 * 1024;
/// The most header bytes read, request line excluded.
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
/// The most header lines read.
pub const MAX_HEADERS: usize = 64;
/// The largest body taken.
pub const MAX_BODY: usize = 64 * 1024;
/// How long a connection may stay silent while its request is read.
pub const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the whole request may take to arrive, however it trickles in.
pub const REQUEST_DEADLINE: Duration = Duration::from_secs(10);
/// How long one write of an answer may take.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// The page's Content Security Policy: everything from this server only, inline style and script (the page is one
/// file), and no framing.
pub const PAGE_CSP: &str = "default-src 'self'; img-src 'self'; style-src 'unsafe-inline'; \
                            script-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'";

/// The headers every answer carries. No CORS header is ever sent.
const COMMON_HEADERS: &str = "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n";

/// A request method the server answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

/// A request that cannot be answered normally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Answer with this status and message.
    Status(u16, String),
    /// Close without answering: the client went away, stayed silent, or sent half a request.
    Close,
}

fn refuse(code: u16, message: impl Into<String>) -> Refusal {
    Refusal::Status(code, message.into())
}

/// The first value of a header, by its lower-case name.
#[must_use]
pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
}

/// Who may talk to the server: the names a `Host` header may carry (without the port), and the port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub hosts: Vec<String>,
    pub port: u16,
}

impl Allowed {
    /// The loopback names, plus the address the server is bound to (`--host`).
    #[must_use]
    pub fn new(bind: IpAddr, port: u16) -> Allowed {
        let mut hosts: Vec<String> = ["127.0.0.1", "localhost", "[::1]"].map(str::to_owned).to_vec();
        let named = match bind {
            IpAddr::V4(ip) => ip.to_string(),
            IpAddr::V6(ip) => format!("[{ip}]"),
        };
        if !hosts.contains(&named) {
            hosts.push(named);
        }
        Allowed { hosts, port }
    }

    /// Whether a `Host` header value names this server.
    #[must_use]
    pub fn host(&self, host: &str) -> bool {
        let host = host.trim().to_ascii_lowercase();
        self.hosts.iter().any(|name| host == format!("{name}:{}", self.port))
    }
}

/// The request line and headers: method, path (without the query), query (without the `?`), and the headers with
/// lower-case names and trimmed values.
pub type Head = (Method, String, String, Vec<(String, String)>);

/// Reads the request line and the headers, enforcing their caps.
pub fn read_head<R: Read>(reader: &mut BufReader<R>) -> Result<Head, Refusal> {
    let line = read_line(reader, MAX_REQUEST_LINE).map_err(|cut| match cut {
        Cut::TooLong => refuse(414, format!("the request line is longer than {MAX_REQUEST_LINE} bytes")),
        Cut::Closed => Refusal::Close,
    })?;
    let line = String::from_utf8(line).map_err(|_| refuse(400, "the request line is not UTF-8"))?;
    let mut parts = line.trim_end_matches(['\r', '\n']).split(' ');
    let (Some(method), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(refuse(400, "a malformed request line"));
    };
    let mut headers = Vec::new();
    let mut budget = MAX_HEADER_BYTES;
    loop {
        let raw = read_line(reader, budget).map_err(|cut| match cut {
            Cut::TooLong => refuse(431, format!("the headers are longer than {MAX_HEADER_BYTES} bytes")),
            Cut::Closed => Refusal::Close,
        })?;
        budget -= raw.len();
        let raw = String::from_utf8(raw).map_err(|_| refuse(400, "a header is not UTF-8"))?;
        let raw = raw.trim_end_matches(['\r', '\n']);
        if raw.is_empty() {
            break;
        }
        if headers.len() == MAX_HEADERS {
            return Err(refuse(431, format!("more than {MAX_HEADERS} header lines")));
        }
        let Some((name, value)) = raw.split_once(':') else {
            return Err(refuse(400, "a malformed header line"));
        };
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    if !version.starts_with("HTTP/1.") {
        return Err(refuse(505, "only HTTP/1.x is spoken here"));
    }
    let method = match method {
        "GET" => Method::Get,
        "POST" => Method::Post,
        other => return Err(refuse(405, format!("{other} is not allowed: use GET or POST"))),
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Ok((method, path.to_owned(), query.to_owned(), headers))
}

/// Checks `Host` (it must name this server) and `Origin` (when sent, it must be this server's own page).
pub fn check_origin(headers: &[(String, String)], allowed: &Allowed) -> Result<(), Refusal> {
    let host = header(headers, "host").unwrap_or_default();
    if !allowed.host(host) {
        return Err(refuse(421, format!("this server does not answer for the host {host:?}")));
    }
    if let Some(origin) = header(headers, "origin")
        && !origin.eq_ignore_ascii_case(&format!("http://{host}"))
    {
        return Err(refuse(403, format!("requests from the origin {origin:?} are not allowed")));
    }
    Ok(())
}

/// Reads the body of a POST: its length must be declared and within [`MAX_BODY`], and it must be JSON.
pub fn read_body<R: Read>(reader: &mut BufReader<R>, headers: &[(String, String)]) -> Result<Vec<u8>, Refusal> {
    if header(headers, "transfer-encoding").is_some() {
        return Err(refuse(501, "Transfer-Encoding is not supported: send a Content-Length"));
    }
    let Some(length) = header(headers, "content-length") else {
        return Err(refuse(411, "a POST needs a Content-Length"));
    };
    let length: usize = length.parse().map_err(|_| refuse(400, "a malformed Content-Length"))?;
    if length > MAX_BODY {
        return Err(refuse(413, format!("the body is larger than {MAX_BODY} bytes")));
    }
    let json = header(headers, "content-type")
        .and_then(|kind| kind.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"));
    if !json {
        return Err(refuse(415, "the body must be application/json"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(|_| Refusal::Close)?;
    Ok(body)
}

/// Why a line could not be read.
enum Cut {
    TooLong,
    Closed,
}

/// Reads one line ending in `\n`, at most `limit` bytes of it.
fn read_line<R: Read>(reader: &mut BufReader<R>, limit: usize) -> Result<Vec<u8>, Cut> {
    let mut line = Vec::new();
    let read = reader.take(limit as u64).read_until(b'\n', &mut line).map_err(|_| Cut::Closed)?;
    if line.ends_with(b"\n") {
        Ok(line)
    } else if read >= limit {
        Err(Cut::TooLong)
    } else {
        Err(Cut::Closed)
    }
}

/// A reader that gives up once a deadline has passed, however the bytes trickle in. Before each read it hands the
/// time left (at most [`READ_TIMEOUT`]) to `set_timeout`, which sets the socket's own read timeout.
pub struct Deadline<R, F> {
    inner: R,
    until: Instant,
    set_timeout: F,
}

impl<R: Read, F: FnMut(Duration) -> std::io::Result<()>> Deadline<R, F> {
    pub fn new(inner: R, within: Duration, set_timeout: F) -> Deadline<R, F> {
        Deadline { inner, until: Instant::now() + within, set_timeout }
    }
}

impl<R: Read, F: FnMut(Duration) -> std::io::Result<()>> Read for Deadline<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "the request took too long"));
        }
        (self.set_timeout)(left.min(READ_TIMEOUT))?;
        self.inner.read(buf)
    }
}

/// One answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Response {
    #[must_use]
    pub fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Response {
        Response { status, content_type, headers: Vec::new(), body }
    }

    /// A JSON answer.
    #[must_use]
    pub fn json(status: u16, value: &impl serde::Serialize) -> Response {
        match serde_json::to_vec(value) {
            Ok(body) => Response::new(status, "application/json", body),
            Err(e) => Response::error(500, &format!("the answer could not be written: {e}")),
        }
    }

    /// A JSON error: `{"error": message}`.
    #[must_use]
    pub fn error(status: u16, message: &str) -> Response {
        let body = serde_json::json!({ "error": message }).to_string().into_bytes();
        Response::new(status, "application/json", body)
    }

    #[must_use]
    pub fn with_header(mut self, name: &'static str, value: impl Into<String>) -> Response {
        self.headers.push((name, value.into()));
        self
    }

    /// The bytes on the wire. A 304 carries no body and no length.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut head = format!("HTTP/1.1 {} {}\r\n", self.status, reason(self.status));
        let has_body = self.status != 304;
        if has_body {
            head.push_str(&format!("Content-Type: {}\r\nContent-Length: {}\r\n", self.content_type, self.body.len()));
        }
        head.push_str(COMMON_HEADERS);
        for (name, value) in &self.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        if has_body {
            bytes.extend_from_slice(&self.body);
        }
        bytes
    }
}

/// The head of a stream of server-sent events: no length, closed when the stream ends.
#[must_use]
pub fn event_stream_head() -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n{COMMON_HEADERS}X-Accel-Buffering: no\r\n\r\n")
}

/// Writes an answer.
pub fn write_response<W: Write>(stream: &mut W, response: &Response) -> std::io::Result<()> {
    stream.write_all(&response.to_bytes())?;
    stream.flush()
}

/// The reason phrase of a status.
#[must_use]
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    type Head = (Method, String, String, Vec<(String, String)>);

    fn head(raw: &[u8]) -> Result<Head, Refusal> {
        read_head(&mut BufReader::new(Cursor::new(raw.to_vec())))
    }

    fn status(result: Result<impl std::fmt::Debug, Refusal>) -> u16 {
        match result {
            Err(Refusal::Status(code, _)) => code,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn reads_a_request_head() {
        let (method, path, query, headers) =
            head(b"GET /api/state?v=3 HTTP/1.1\r\nHost: 127.0.0.1:8791\r\nX-Thing:  a b \r\n\r\n").expect("it reads");
        assert_eq!((method, path.as_str(), query.as_str()), (Method::Get, "/api/state", "v=3"));
        assert_eq!(headers, [("host".to_owned(), "127.0.0.1:8791".to_owned()), ("x-thing".into(), "a b".into())]);
        let (method, ..) = head(b"POST /api/click HTTP/1.0\n\n").expect("bare newlines read too");
        assert_eq!(method, Method::Post);
    }

    #[test]
    fn overlong_request_line_is_414() {
        let mut raw = b"GET /".to_vec();
        raw.extend(vec![b'a'; MAX_REQUEST_LINE]);
        raw.extend_from_slice(b" HTTP/1.1\r\n\r\n");
        assert_eq!(status(head(&raw)), 414);
    }

    #[test]
    fn headers_over_cap_are_431() {
        let mut big = b"GET / HTTP/1.1\r\n".to_vec();
        big.extend_from_slice(format!("X-Big: {}\r\n\r\n", "b".repeat(MAX_HEADER_BYTES)).as_bytes());
        assert_eq!(status(head(&big)), 431, "too many bytes");
        let mut many = b"GET / HTTP/1.1\r\n".to_vec();
        for i in 0..=MAX_HEADERS {
            many.extend_from_slice(format!("X-{i}: 1\r\n").as_bytes());
        }
        many.extend_from_slice(b"\r\n");
        assert_eq!(status(head(&many)), 431, "too many lines");
    }

    #[test]
    fn only_get_and_post_are_allowed() {
        for method in ["PUT", "DELETE", "HEAD", "OPTIONS", "PATCH"] {
            assert_eq!(status(head(format!("{method} / HTTP/1.1\r\n\r\n").as_bytes())), 405, "{method}");
        }
        assert_eq!(status(head(b"GET / HTTP/2\r\n\r\n")), 505);
        assert_eq!(status(head(b"GET /\r\n\r\n")), 400);
        assert_eq!(status(head(b"GET / HTTP/1.1\r\nno colon\r\n\r\n")), 400);
    }

    #[test]
    fn a_silent_or_cut_client_is_closed_without_an_answer() {
        assert_eq!(head(b""), Err(Refusal::Close));
        assert_eq!(head(b"GET / HTTP/1.1\r\nHost: x"), Err(Refusal::Close));
    }

    fn body(raw: &[u8], pairs: &[(&str, &str)]) -> Result<Vec<u8>, Refusal> {
        read_body(&mut BufReader::new(Cursor::new(raw.to_vec())), &headers(pairs))
    }

    #[test]
    fn post_bodies_are_bounded_and_json() {
        let json = [("content-type", "application/json; charset=utf-8"), ("content-length", "7")];
        assert_eq!(body(b"{\"a\":1}tail", &json).expect("it reads"), b"{\"a\":1}");
        assert_eq!(status(body(b"{}", &[("content-type", "application/json")])), 411);
        let chunked = [("content-type", "application/json"), ("transfer-encoding", "chunked")];
        assert_eq!(status(body(b"2\r\n{}\r\n0\r\n\r\n", &chunked)), 501);
        let huge = (MAX_BODY + 1).to_string();
        assert_eq!(status(body(b"", &[("content-type", "application/json"), ("content-length", &huge)])), 413);
        assert_eq!(status(body(b"a=1", &[("content-type", "text/plain"), ("content-length", "3")])), 415);
        assert_eq!(status(body(b"{}", &[("content-length", "2")])), 415);
        assert_eq!(status(body(b"{}", &[("content-type", "application/json"), ("content-length", "x")])), 400);
        assert_eq!(body(b"{}", &[("content-type", "application/json"), ("content-length", "9")]), Err(Refusal::Close));
    }

    #[test]
    fn host_and_origin_must_name_this_server() {
        let allowed = Allowed::new("127.0.0.1".parse().expect("ip"), 8791);
        for host in ["127.0.0.1:8791", "localhost:8791", "LOCALHOST:8791", "[::1]:8791"] {
            assert_eq!(check_origin(&headers(&[("host", host)]), &allowed), Ok(()), "{host}");
        }
        for host in ["evil.example:8791", "127.0.0.1:80", "127.0.0.1", ""] {
            assert_eq!(status(check_origin(&headers(&[("host", host)]), &allowed)), 421, "{host:?}");
        }
        assert_eq!(status(check_origin(&[], &allowed)), 421, "no Host at all");
        let same = headers(&[("host", "localhost:8791"), ("origin", "http://localhost:8791")]);
        assert_eq!(check_origin(&same, &allowed), Ok(()));
        for origin in ["http://evil.example", "null", "http://127.0.0.1:8791", "https://localhost:8791"] {
            let cross = headers(&[("host", "localhost:8791"), ("origin", origin)]);
            assert_eq!(status(check_origin(&cross, &allowed)), 403, "{origin}");
        }
        let lan = Allowed::new("192.168.0.9".parse().expect("ip"), 9000);
        assert_eq!(check_origin(&headers(&[("host", "192.168.0.9:9000")]), &lan), Ok(()), "the --host address");
        assert_eq!(check_origin(&headers(&[("host", "localhost:9000")]), &lan), Ok(()));
        let v6 = Allowed::new("::1".parse().expect("ip"), 7);
        assert_eq!(check_origin(&headers(&[("host", "[::1]:7")]), &v6), Ok(()));
    }

    #[test]
    fn every_answer_is_uncached_unsniffed_closed_and_has_no_cors() {
        let bytes = Response::error(404, "nothing here").to_bytes();
        let text = String::from_utf8(bytes).expect("utf-8");
        assert!(text.starts_with("HTTP/1.1 404 Not Found\r\n"), "{text}");
        for header in ["Cache-Control: no-store", "X-Content-Type-Options: nosniff", "Connection: close"] {
            assert!(text.contains(header), "{header} in {text}");
        }
        assert!(text.contains("Content-Type: application/json\r\n"), "{text}");
        assert!(!text.to_ascii_lowercase().contains("access-control"), "{text}");
        assert!(text.ends_with("\r\n\r\n{\"error\":\"nothing here\"}"), "{text}");
        let not_modified =
            String::from_utf8(Response::new(304, "image/png", b"png".to_vec()).to_bytes()).expect("utf-8");
        assert!(not_modified.ends_with("\r\n\r\n") && !not_modified.contains("Content-Length"), "{not_modified}");
        let page = Response::new(200, "text/html", Vec::new()).with_header("X-Frame-Options", "DENY").to_bytes();
        assert!(String::from_utf8(page).expect("utf-8").contains("X-Frame-Options: DENY\r\n"));
    }

    #[test]
    fn the_page_policy_allows_nothing_from_elsewhere() {
        for part in ["default-src 'self'", "connect-src 'self'", "frame-ancestors 'none'", "img-src 'self'"] {
            assert!(PAGE_CSP.contains(part), "{part}");
        }
        assert!(!PAGE_CSP.contains('*') && !PAGE_CSP.contains("http"));
    }

    /// A reader that hands out one byte per read, slowly: the request deadline cuts it off however long its
    /// headers would be.
    struct Trickle(usize);

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(Duration::from_millis(5));
            self.0 += 1;
            buf[0] = if self.0 % 40 == 0 { b'\n' } else { b'a' };
            Ok(1)
        }
    }

    #[test]
    fn the_request_deadline_cuts_off_a_trickle() {
        let started = std::time::Instant::now();
        let reader = Deadline::new(Trickle(0), Duration::from_millis(150), |_| Ok(()));
        let result = read_head(&mut BufReader::with_capacity(1, reader));
        assert_eq!(result, Err(Refusal::Close));
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    }
}
