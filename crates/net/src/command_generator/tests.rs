use super::*;

struct Chunks(Vec<Vec<u8>>);
impl ChunkReader for Chunks {
    fn read_chunk(&mut self, buf: &mut [u8]) -> Option<usize> {
        if self.0.is_empty() {
            return None;
        }
        let c = self.0.remove(0);
        buf[..c.len()].copy_from_slice(&c);
        Some(c.len())
    }
}

#[test]
fn http_header_is_96_bytes() {
    assert_eq!(HTTP_RESPONSE_HEADER.len(), 96);
    assert!(HTTP_RESPONSE_HEADER.ends_with(b"\n\r\n"));
}

#[test]
fn magics_match_strings() {
    assert_eq!(u32::from_le_bytes(*b"POST"), POST_MAGIC);
    assert_eq!(u32::from_le_bytes(*b"HTTP"), HTTP_MAGIC);
}

#[test]
fn read_line_strips_cr_and_keeps_rest() {
    let mut src = Chunks(vec![b"abc\r\ndef\nxy".to_vec()]);
    let mut buf = Vec::new();
    assert_eq!(read_line(&mut src, &mut buf, u32::MAX).unwrap(), b"abc");
    assert_eq!(read_line(&mut src, &mut buf, u32::MAX).unwrap(), b"def");
    // No newline, read fails -> whole buffer, buffer kept.
    assert_eq!(read_line(&mut src, &mut buf, u32::MAX).unwrap(), b"xy");
    assert_eq!(buf, b"xy");
}

#[test]
fn read_line_lone_newline_and_cr() {
    let mut src = Chunks(vec![b"\n\r\n".to_vec()]);
    let mut buf = Vec::new();
    assert_eq!(read_line(&mut src, &mut buf, u32::MAX).unwrap(), b"");
    assert_eq!(read_line(&mut src, &mut buf, u32::MAX).unwrap(), b"");
    assert!(read_line(&mut src, &mut buf, u32::MAX).is_none());
}

#[test]
fn read_line_honours_max_len() {
    let mut src = Chunks(vec![b"cmd=moneyXXXX".to_vec()]);
    let mut buf = Vec::new();
    assert_eq!(read_line(&mut src, &mut buf, 9).unwrap(), b"cmd=money");
}

#[test]
fn raw_protocol_takes_whole_first_line() {
    let mut src = Chunks(vec![b"  weaknesspays  \r\nignored\n".to_vec()]);
    let (cmd, p) = read_command_input(&mut src).unwrap();
    assert_eq!(p, CommunicationProtocol::RawLine);
    assert_eq!(cmd, b"  weaknesspays  "); // not trimmed in raw mode
}

#[test]
fn post_must_be_first_and_need_http() {
    assert!(is_http_post_line(b"POST / HTTP/1.1"));
    assert!(!is_http_post_line(b"post / HTTP/1.1"));
    assert!(!is_http_post_line(b" POST / HTTP/1.1"));
    assert!(!is_http_post_line(b"POST / HTTP1.1"));
    assert!(!is_http_post_line(b"GET / HTTP/1.1"));
}

#[test]
fn http_protocol_uses_body_after_blank_line() {
    let req = b"POST /cmd HTTP/1.1\r\nHost: x\r\nContent-Length: 18\r\n\r\ncommand=hello+world";
    let mut src = Chunks(vec![req[..20].to_vec(), req[20..].to_vec()]);
    let (cmd, p) = read_command_input(&mut src).unwrap();
    assert_eq!(p, CommunicationProtocol::HttpPost);
    // content-length 18 cuts the body: "command=hello+worl"
    assert_eq!(cmd, b"hello worl");
}

#[test]
fn decode_http_line() {
    assert_eq!(decode_http_command_line(b"c=a+b%21%7e"), b"a b!~");
    assert_eq!(decode_http_command_line(b"x=y=z"), b"y=z");
    assert_eq!(decode_http_command_line(b"no+equals"), b"no equals");
    assert_eq!(decode_http_command_line(b"c=  pad  "), b"pad");
    assert_eq!(decode_http_command_line(b"c=ab%4"), b"ab");
    assert_eq!(decode_http_command_line(b"c=ab%"), b"ab");
    assert_eq!(decode_http_command_line(b"c=%zz!"), b"\0!");
}

/// Trimming strips only spaces and tabs from both ends, so CR, LF, VT and FF characters decoded at the ends remain part of the command.
#[test]
fn decode_trims_only_spaces_and_tabs() {
    assert_eq!(decode_http_command_line(b"c=%20%09x%09+"), b"x");
    assert_eq!(decode_http_command_line(b"c=money%0D"), b"money\r");
    assert_eq!(decode_http_command_line(b"c=%0A%09+cmd+%09%0B"), b"\n\t cmd \t\x0b");
    assert_eq!(decode_http_command_line(b"c=%0C"), b"\x0c");
    assert_eq!(trim(b" \t \t"), b"");
    assert_eq!(trim(b"\r\n"), b"\r\n");
}

#[test]
fn hex_parser_matches_rizzo() {
    assert_eq!(atou32_hex(b"7e"), 0x7e);
    assert_eq!(atou32_hex(b"FF"), 0xff);
    assert_eq!(atou32_hex(b" 5"), 5);
    assert_eq!(atou32_hex(b"g1"), 0);
    assert_eq!(atou32_hex(b"0x1f"), 0x1f);
    assert_eq!(atou32_hex(b"123456789"), 0x12345678);
}

#[test]
fn atoi_like_libc() {
    assert_eq!(c_atoi(b" 42abc"), 42);
    assert_eq!(c_atoi(b"-7"), -7);
    assert_eq!(c_atoi(b"x"), 0);
    assert_eq!(c_atoi(b"\x0b\x0c+12"), 12);
    // Inside `long`: exact value, then the int cast keeps the low 32 bits.
    assert_eq!(c_atoi(b"4294967297"), 1);
    assert_eq!(c_atoi(b"9223372036854775807"), -1);
    assert_eq!(c_atoi(b"-9223372036854775808"), 0);
    // Outside `long`: strtol saturates (LONG_MAX -> -1, LONG_MIN -> 0).
    assert_eq!(c_atoi(b"99999999999999999999"), -1);
    assert_eq!(c_atoi(b"-99999999999999999999"), 0);
    assert_eq!(c_atoi(b"9223372036854775808"), -1);
}

/// Content-Length past `long` range: atoi gives -1, so the body has no
/// limit (2^64 + 3 wrapped would have been a limit of 3: "c=a").
#[test]
fn huge_content_length_means_unbounded() {
    let req = b"POST / HTTP/1.1\r\nContent-Length: 18446744073709551619\r\n\r\nc=abc";
    let (cmd, p) = read_command_input(&mut Chunks(vec![req.to_vec()])).unwrap();
    assert_eq!(p, CommunicationProtocol::HttpPost);
    assert_eq!(cmd, b"abc");
}

/// A reader that hands out scripted results and counts calls.
struct Script(Vec<io::Result<Vec<u8>>>, usize);
impl Read for Script {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.1 += 1;
        if self.0.is_empty() {
            return Ok(0);
        }
        let r = self.0.remove(0)?;
        buf[..r.len()].copy_from_slice(&r);
        Ok(r.len())
    }
}

#[test]
fn socket_reader_latches_close_and_timeout() {
    let mut buf = [0u8; 8];
    // Timeout: None, and later reads do not touch the socket again.
    let mut r =
        SocketReader::new(Script(vec![Ok(b"ab".to_vec()), Err(ErrorKind::WouldBlock.into()), Ok(b"late".to_vec())], 0));
    assert_eq!(r.read_chunk(&mut buf), Some(2));
    assert_eq!(r.read_chunk(&mut buf), None);
    assert!(r.is_closed());
    assert_eq!(r.read_chunk(&mut buf), None);
    assert_eq!(r.inner.1, 2, "no recv after the timeout");
    // Peer close: same.
    let mut r = SocketReader::new(Script(vec![Ok(vec![]), Ok(b"x".to_vec())], 0));
    assert_eq!(r.read_chunk(&mut buf), None);
    assert_eq!(r.read_chunk(&mut buf), None);
    assert_eq!(r.inner.1, 1);
}

/// EINTR is an error for the original `Read` (WSA 10004, not 10035/10036):
/// that read fails, but the socket stays open for the next one.
#[test]
fn socket_reader_eintr_fails_once() {
    let mut buf = [0u8; 8];
    let mut r = SocketReader::new(Script(vec![Err(ErrorKind::Interrupted.into()), Ok(b"x\n".to_vec())], 0));
    assert_eq!(r.read_chunk(&mut buf), None);
    assert!(!r.is_closed());
    assert_eq!(r.read_chunk(&mut buf), Some(2));
}

#[test]
fn output_formats() {
    assert_eq!(build_command_output(b"c", b"r", CommunicationProtocol::RawLine), b"r\n");
    let http = build_command_output(b"cmd", b"res", CommunicationProtocol::HttpPost);
    let mut expect = HTTP_RESPONSE_HEADER.to_vec();
    expect.extend_from_slice(b"Command:\n   cmd\nResult:\n   res\n");
    assert_eq!(http, expect);
}

#[test]
fn query_interface_ids() {
    let mut console = NetCommandGenerator::new();
    assert_eq!(console.query_interface(1), Some(QueryTarget::This));
    assert_eq!(console.query_interface(733848421), Some(QueryTarget::This));
    assert_eq!(console.query_interface(733848424), Some(QueryTarget::This));
    assert_eq!(console.query_interface(1159894186), Some(QueryTarget::MessageTarget));
    assert_eq!(console.query_interface(733848422), None);
    assert_eq!(console.query_interface(0x8000_0001), None);
}

/// A successful the interface lookup is an `AddRef`; a failed one is not.
#[test]
fn query_interface_adds_a_reference() {
    let mut console = NetCommandGenerator::new();
    console.add_ref();
    assert_eq!(console.query_interface(IID_IGZMESSAGETARGET2), Some(QueryTarget::MessageTarget));
    assert_eq!(console.ref_count(), 2);
    assert_eq!(console.query_interface(42), None);
    assert_eq!(console.ref_count(), 2);
    // Releasing the QI reference leaves the owner's one alive.
    assert_eq!(console.release(), 1);
}

#[test]
fn execute_without_server_returns_2() {
    let console = NetCommandGenerator::new();
    assert_eq!(console.execute_command(b"x"), (2, String::new()));
}
