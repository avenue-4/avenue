//! Integration test: a real TCP client talks to the console.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use net::NetCommandGenerator;
use net::ids::{COMMAND_PORT, IDLE_MESSAGE_TYPE};

fn loopback_any_port() -> SocketAddr {
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
}

fn echo_server() -> Box<dyn net::CommandServer> {
    Box::new(|cmd: &str| (1, format!("ran <{cmd}>")))
}

/// Run the client on another thread while the "main thread" pumps idle
/// messages, like the game loop would.
fn exchange(console: &mut NetCommandGenerator, request: Vec<u8>) -> Vec<u8> {
    let addr = console.local_addr().expect("listening");
    let (tx, rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(&request).unwrap();
        let mut reply = Vec::new();
        s.read_to_end(&mut reply).unwrap();
        tx.send(()).unwrap();
        reply
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "console never answered");
        console.do_message(IDLE_MESSAGE_TYPE);
        thread::sleep(Duration::from_millis(20));
    }
    client.join().unwrap()
}

#[test]
fn default_bind_is_loopback_on_25795() {
    let console = NetCommandGenerator::new();
    assert!(!console.is_listening());
    assert_eq!(console.bind_address(), SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, COMMAND_PORT)));
    assert_eq!(console.bind_address().to_string(), "127.0.0.1:25795");
}

#[test]
fn raw_line_round_trip() {
    let mut console = NetCommandGenerator::with_bind_address(loopback_any_port());
    console.set_command_server(Some(echo_server()));
    assert!(console.init());
    assert!(console.is_listening());
    let reply = exchange(&mut console, b"moolah 1000\r\n".to_vec());
    assert_eq!(reply, b"ran <moolah 1000>\n");
    // One connection per command: the console keeps listening.
    let reply = exchange(&mut console, b"second\n".to_vec());
    assert_eq!(reply, b"ran <second>\n");
    console.shutdown();
    assert!(!console.is_listening());
}

#[test]
fn http_post_round_trip() {
    let mut console = NetCommandGenerator::with_bind_address(loopback_any_port());
    console.set_command_server(Some(echo_server()));
    console.init();
    let body = "cmd=weakness+pays%21";
    let req = format!(
        "POST /console HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    let reply = exchange(&mut console, req.into_bytes());
    let expected = b"HTTP/1.1 200 OK\nServer: cRZNetCommandGenerator/1.0\nContent-type: text/plain\nConnection: close\n\r\nCommand:\n   weakness pays!\nResult:\n   ran <weakness pays!>\n";
    assert_eq!(String::from_utf8_lossy(&reply), String::from_utf8_lossy(expected));
}

#[test]
fn no_command_server_answers_empty_line() {
    let mut console = NetCommandGenerator::with_bind_address(loopback_any_port());
    console.init();
    let reply = exchange(&mut console, b"anything\n".to_vec());
    assert_eq!(reply, b"\n");
}

#[test]
fn polls_at_most_every_251_ms() {
    let mut console = NetCommandGenerator::with_bind_address(loopback_any_port());
    console.set_command_server(Some(echo_server()));
    console.init();
    let addr = console.local_addr().unwrap();
    let mut s = TcpStream::connect(addr).unwrap();
    s.write_all(b"x\n").unwrap();
    // Right after Init the timer is < 251 ms: the idle message must not serve.
    console.do_message(IDLE_MESSAGE_TYPE);
    s.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let mut b = [0u8; 8];
    assert!(s.read(&mut b).is_err(), "served before the 251 ms threshold");
    // Other message types are ignored.
    thread::sleep(Duration::from_millis(260));
    console.do_message(IDLE_MESSAGE_TYPE + 1);
    assert!(s.read(&mut b).is_err());
    console.do_message(IDLE_MESSAGE_TYPE);
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut reply = Vec::new();
    s.read_to_end(&mut reply).unwrap();
    assert_eq!(reply, b"ran <x>\n");
}

#[test]
fn bind_failure_leaves_console_deaf_but_initialised() {
    let mut first = NetCommandGenerator::with_bind_address(loopback_any_port());
    first.init();
    let taken = first.local_addr().unwrap();
    let mut second = NetCommandGenerator::with_bind_address(taken);
    assert!(second.init());
    assert!(second.is_initialized());
    assert!(!second.is_listening());
    assert!(second.last_error().is_some());
    assert!(!second.check_for_commands());
}
