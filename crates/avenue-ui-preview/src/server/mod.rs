//! The local HTTP inspector: an accept thread, one short thread per connection, and the render thread that owns the
//! engine.
//!
//! - The **render thread** builds the engine itself (the Blitz document never crosses threads) and runs its loop:
//!   it answers [`Command`]s from the connections, steps time, asks the watcher for theme changes every
//!   [`POLL_INTERVAL`](crate::watcher::POLL_INTERVAL), repaints, and publishes new frames, reloads, logged calls and
//!   errors to the [`Hub`]. It wakes every 33 ms while something moves and every 300 ms otherwise.
//! - The **accept thread** hands each connection to a short thread of its own, at most
//!   [`MAX_CONNECTIONS`] at once (more get an immediate 503). A connection asks the engine through a channel and waits
//!   at most [`ENGINE_TIMEOUT`] for the answer (503 after that). PNG encoding happens on the connection's thread,
//!   once per frame version, so input never waits for it.
//! - `/events` connections ([`sse`]) wait on the hub, at most [`MAX_SSE`] of them.
//!
//! The server binds to the loopback address unless told otherwise; [`http`] holds the request limits and the
//! `Host`/`Origin` checks.

pub mod http;
pub mod routes;
pub mod sse;

use std::io::{BufReader, Read};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use sse::{Cursor, Event, HEARTBEAT, Hub, MAX_SSE, Wait};

use self::http::{Allowed, Deadline, Method, Refusal, Response, header};
use self::routes::Route;
use crate::api::{ApiAction, ApiError, Command, EngineApi, ReloadReport, Reply};

/// The port the preview listens on when none is given.
pub const DEFAULT_PORT: u16 = 8791;

/// The most connections served at once.
pub const MAX_CONNECTIONS: usize = 64;

/// How long a connection waits for the engine's answer.
pub const ENGINE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the render loop sleeps between steps while something moves (about 30 frames a second).
const BUSY_WAIT: Duration = Duration::from_millis(33);

/// How long the render loop sleeps between steps while nothing moves.
const IDLE_WAIT: Duration = Duration::from_millis(300);

/// The longest step of time the loop hands the engine, in seconds.
const MAX_STEP: f32 = 0.1;

/// How many panics in a row stop the render loop.
const MAX_PANICS: u32 = 3;

/// How many bytes of an unread request are drained after an early answer, so the client reads the answer instead
/// of a reset connection.
const MAX_DRAIN: u64 = 1 << 20;

/// How the server runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerConfig {
    /// The address to bind: loopback unless asked otherwise.
    pub host: IpAddr,
    /// 0 lets the system pick a free port; [`Server::addr`] tells which.
    pub port: u16,
    pub max_connections: usize,
    pub max_sse: usize,
    /// How long a quiet event stream waits before a `: ping`.
    pub heartbeat: Duration,
    pub engine_timeout: Duration,
    /// How often the engine is asked whether the theme changed.
    pub watch_every: Duration,
}

impl Default for ServerConfig {
    fn default() -> ServerConfig {
        ServerConfig {
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: DEFAULT_PORT,
            max_connections: MAX_CONNECTIONS,
            max_sse: MAX_SSE,
            heartbeat: HEARTBEAT,
            engine_timeout: ENGINE_TIMEOUT,
            watch_every: crate::watcher::POLL_INTERVAL,
        }
    }
}

/// The warning printed when the server listens on more than the loopback address.
#[must_use]
pub fn exposure_warning(host: IpAddr, port: u16) -> Option<String> {
    (!host.is_loopback()).then(|| {
        format!(
            "warning: the preview API has no authentication; anyone who can reach {} can drive it",
            SocketAddr::new(host, port)
        )
    })
}

/// One command for the render thread, and where its answer goes.
struct Job {
    command: Command,
    reply: SyncSender<Reply>,
}

/// What every connection shares.
struct Shared {
    hub: Arc<Hub>,
    jobs: Sender<Job>,
    allowed: Allowed,
    config: ServerConfig,
    live: AtomicUsize,
    streams: AtomicUsize,
}

/// Gives a slot back when a connection ends, however it ends.
struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Takes a slot of `counter` when one of `max` is free.
fn take_slot(counter: &AtomicUsize, max: usize) -> Option<Slot<'_>> {
    let taken = counter.fetch_add(1, Ordering::SeqCst);
    let slot = Slot(counter);
    (taken < max).then_some(slot)
}

/// A running preview server.
pub struct Server {
    addr: SocketAddr,
    hub: Arc<Hub>,
    jobs: Sender<Job>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    render: Option<JoinHandle<()>>,
}

impl Server {
    /// Binds, builds the engine on its own render thread with `build`, and starts serving. Returns once the first
    /// frame is ready, or with the reason the address or the engine failed.
    pub fn start<E, F>(config: ServerConfig, build: F) -> Result<Server, String>
    where
        E: EngineApi + 'static,
        F: FnOnce() -> Result<E, String> + Send + 'static,
    {
        let listener = TcpListener::bind((config.host, config.port))
            .map_err(|e| format!("cannot listen on {}: {e}", SocketAddr::new(config.host, config.port)))?;
        let addr = listener.local_addr().map_err(|e| format!("cannot read the bound address: {e}"))?;
        let hub = Arc::new(Hub::default());
        let (jobs, receiver) = mpsc::channel::<Job>();
        let (ready_send, ready) = mpsc::channel::<Result<(), String>>();
        let render_hub = Arc::clone(&hub);
        let render_config = config.clone();
        let render = std::thread::Builder::new()
            .name("ui-preview-render".into())
            .spawn(move || {
                let built = catch_unwind(AssertUnwindSafe(build)).unwrap_or_else(|panic| {
                    Err(format!("the engine panicked while starting: {}", panic_text(&*panic)))
                });
                match built {
                    Ok(mut engine) => {
                        if let Ok(frame) = catch_unwind(AssertUnwindSafe(|| engine.frame())) {
                            render_hub.publish_frame(frame);
                        }
                        let _ = ready_send.send(Ok(()));
                        render_loop(&mut engine, &receiver, &render_hub, &render_config);
                    }
                    Err(e) => {
                        let _ = ready_send.send(Err(e));
                    }
                }
                render_hub.close();
            })
            .map_err(|e| format!("cannot start the render thread: {e}"))?;
        match ready.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = render.join();
                return Err(e);
            }
            Err(_) => {
                let _ = render.join();
                return Err("the render thread stopped while starting".into());
            }
        }
        let shared = Arc::new(Shared {
            hub: Arc::clone(&hub),
            jobs: jobs.clone(),
            allowed: Allowed::new(config.host, addr.port()),
            config,
            live: AtomicUsize::new(0),
            streams: AtomicUsize::new(0),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let accept_stop = Arc::clone(&stop);
        let accept = std::thread::Builder::new()
            .name("ui-preview-accept".into())
            .spawn(move || accept_loop(&listener, &shared, &accept_stop))
            .map_err(|e| format!("cannot start the accept thread: {e}"))?;
        Ok(Server { addr, hub, jobs, stop, accept: Some(accept), render: Some(render) })
    }

    /// The address bound: the system's pick for port 0.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The events the inspector streams, for a reader in the same process (the command line's picture writer).
    #[must_use]
    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    /// The inspector's address, as a browser opens it.
    #[must_use]
    pub fn url(&self) -> String {
        let host = if self.addr.ip().is_unspecified() { IpAddr::V4(Ipv4Addr::LOCALHOST) } else { self.addr.ip() };
        format!("http://{}", SocketAddr::new(host, self.addr.port()))
    }

    /// Serves until the render thread stops (the process is ended with Ctrl+C).
    pub fn wait(mut self) {
        if let Some(render) = self.render.take() {
            let _ = render.join();
        }
    }

    /// Stops serving: the render loop ends, every stream closes and the threads are joined.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let (reply, _answer) = mpsc::sync_channel(1);
        let _ = self.jobs.send(Job { command: Command::Shutdown, reply });
        if let Some(render) = self.render.take() {
            let _ = render.join();
        }
        self.hub.close();
        // Wakes the accept thread, which is waiting for a connection.
        let wake = if self.addr.ip().is_unspecified() {
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), self.addr.port())
        } else {
            self.addr
        };
        let _ = TcpStream::connect_timeout(&wake, Duration::from_secs(1));
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if self.render.is_some() || self.accept.is_some() {
            self.shutdown();
        }
    }
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_owned())
}

/// The render thread's loop: commands, time, the watcher, repaints.
fn render_loop<E: EngineApi>(engine: &mut E, jobs: &Receiver<Job>, hub: &Hub, config: &ServerConfig) {
    let mut last = Instant::now();
    let mut next_watch = last + config.watch_every;
    let mut busy = true;
    let mut panics = 0;
    loop {
        let now = Instant::now();
        let wait = if busy { BUSY_WAIT } else { IDLE_WAIT }.min(next_watch.saturating_duration_since(now));
        match jobs.recv_timeout(wait) {
            Ok(job) => {
                let mut job = Some(job);
                // A burst of commands is answered before time moves on.
                while let Some(next) = job.take() {
                    if !run_job(engine, next, hub) {
                        return;
                    }
                    job = jobs.try_recv().ok();
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f32().min(MAX_STEP);
        last = now;
        let watch = now >= next_watch;
        if watch {
            next_watch = now + config.watch_every;
        }
        let stepped = catch_unwind(AssertUnwindSafe(|| {
            let busy = engine.step(dt);
            let report = if watch { engine.poll_watch() } else { None };
            (busy, report, engine.repaint(), engine.drain_log(), engine.drain_errors())
        }));
        match stepped {
            Ok((moving, report, frame, log, errors)) => {
                panics = 0;
                busy = moving;
                if let Some(report) = report {
                    hub.push(Event::Reload(report));
                }
                for call in log {
                    hub.push(Event::Log(call));
                }
                for message in errors {
                    hub.push(Event::Error(message));
                }
                if let Some(frame) = frame {
                    hub.publish_frame(frame);
                }
            }
            Err(panic) => {
                panics += 1;
                hub.push(Event::Error(format!("the renderer stopped: {}", panic_text(&*panic))));
                if panics >= MAX_PANICS {
                    hub.push(Event::Error("the renderer stopped for good; restart the preview".into()));
                    return;
                }
            }
        }
    }
}

/// Answers one command; false when it was the order to stop.
fn run_job<E: EngineApi>(engine: &mut E, job: Job, hub: &Hub) -> bool {
    if job.command == Command::Shutdown {
        return false;
    }
    let reload = matches!(job.command, Command::Action(ApiAction::Reload));
    let reply = catch_unwind(AssertUnwindSafe(|| engine.handle(job.command))).unwrap_or_else(|panic| {
        let message = format!("the renderer stopped: {}", panic_text(&*panic));
        hub.push(Event::Error(message.clone()));
        Reply::Error(ApiError::internal(message))
    });
    if let Reply::Frame(frame) = &reply {
        hub.publish_frame(frame.clone());
    }
    let _ = job.reply.send(reply);
    // A reload asked by hand is announced like one the watcher started.
    if reload && let Ok(Reply::State(view)) = catch_unwind(AssertUnwindSafe(|| engine.handle(Command::State))) {
        hub.push(Event::Reload(ReloadReport {
            reloads: view.reloads,
            errors: view.errors.clone(),
            sass_disabled: view.sass_disabled,
        }));
    }
    true
}

/// Hands each connection to a thread of its own, within the connection cap.
fn accept_loop(listener: &TcpListener, shared: &Arc<Shared>, stop: &AtomicBool) {
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            // Out of file handles or a connection reset before it was accepted: try again shortly.
            std::thread::sleep(Duration::from_millis(10));
            continue;
        };
        if shared.live.load(Ordering::SeqCst) >= shared.config.max_connections {
            refuse_busy(&stream, "too many connections");
            continue;
        }
        shared.live.fetch_add(1, Ordering::SeqCst);
        let mine = Arc::clone(shared);
        let spawned = std::thread::Builder::new().name("ui-preview-http".into()).spawn(move || {
            let _slot = Slot(&mine.live);
            serve(&stream, &mine);
        });
        if spawned.is_err() {
            shared.live.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Answers 503 at once, on the accept thread: the answer is a few bytes, written with a short timeout.
fn refuse_busy(stream: &TcpStream, why: &str) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = http::write_response(&mut &*stream, &Response::error(503, why));
    let _ = stream.shutdown(Shutdown::Write);
}

/// What a request turned into.
enum Handled {
    Answer(Response),
    Events,
    Close,
}

/// Serves one connection: one request, one answer (or an event stream).
fn serve(stream: &TcpStream, shared: &Shared) {
    let _ = stream.set_write_timeout(Some(http::WRITE_TIMEOUT));
    let deadline = Deadline::new(stream, http::REQUEST_DEADLINE, |left| stream.set_read_timeout(Some(left)));
    let mut reader = BufReader::new(deadline);
    match handle(&mut reader, shared) {
        Handled::Answer(response) => {
            if http::write_response(&mut &*stream, &response).is_ok() {
                finish(stream);
            }
        }
        Handled::Events => match take_slot(&shared.streams, shared.config.max_sse) {
            Some(_slot) => {
                let _ = stream.set_read_timeout(None);
                let _ = sse::stream(stream, &shared.hub, shared.config.heartbeat);
            }
            None => {
                let refused = Response::error(503, &format!("at most {} event streams", shared.config.max_sse));
                if http::write_response(&mut &*stream, &refused).is_ok() {
                    finish(stream);
                }
            }
        },
        Handled::Close => {}
    }
}

/// Closes our side and drains what the client may still be sending, so it reads the answer rather than a reset.
fn finish(stream: &TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let until = Instant::now() + Duration::from_secs(1);
    let mut rest = stream.take(MAX_DRAIN);
    let mut sink = [0_u8; 4096];
    while Instant::now() < until && matches!(rest.read(&mut sink), Ok(n) if n > 0) {}
}

fn handle<R: Read>(reader: &mut BufReader<R>, shared: &Shared) -> Handled {
    match request(reader, shared) {
        Ok(handled) => handled,
        Err(Refusal::Status(code, message)) => Handled::Answer(Response::error(code, &message)),
        Err(Refusal::Close) => Handled::Close,
    }
}

fn request<R: Read>(reader: &mut BufReader<R>, shared: &Shared) -> Result<Handled, Refusal> {
    let (method, path, _query, headers) = http::read_head(reader)?;
    http::check_origin(&headers, &shared.allowed)?;
    let route = match routes::find(method, &path) {
        Ok(route) => route,
        Err(response) => return Ok(Handled::Answer(response)),
    };
    let command = match route {
        Route::Page => return Ok(Handled::Answer(routes::page())),
        Route::Events => return Ok(Handled::Events),
        _ if method == Method::Post => {
            let body = http::read_body(reader, &headers)?;
            match routes::post_command(route, &body) {
                Ok(command) => command,
                Err(response) => return Ok(Handled::Answer(response)),
            }
        }
        _ => match routes::get_command(route) {
            Some(command) => command,
            None => return Ok(Handled::Answer(Response::error(404, "nothing here"))),
        },
    };
    let reply = match ask(shared, command) {
        Ok(reply) => reply,
        Err(response) => return Ok(Handled::Answer(response)),
    };
    Ok(Handled::Answer(routes::answer(route, reply, header(&headers, "if-none-match"), &shared.hub)))
}

/// Sends a command to the render thread and waits for its answer.
fn ask(shared: &Shared, command: Command) -> Result<Reply, Response> {
    let (reply, answer) = mpsc::sync_channel(1);
    if shared.jobs.send(Job { command, reply }).is_err() {
        return Err(Response::error(503, "the renderer stopped"));
    }
    answer.recv_timeout(shared.config.engine_timeout).map_err(|e| match e {
        RecvTimeoutError::Timeout => Response::error(503, "the renderer is busy"),
        RecvTimeoutError::Disconnected => Response::error(503, "the renderer stopped"),
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicU64;

    use avenue_ui::UiStateSnapshot;
    use serde_json::{Value, json};

    use super::*;
    use crate::api::{
        CallLog, ClickTarget, ErrorView, FrameRef, Hitbox, Outcome, SceneInfo, SceneReport, SizeView, StateView,
        ThemeView,
    };

    /// What the tests make the stand-in engine do.
    #[derive(Default)]
    struct Script {
        commands: Mutex<Vec<Command>>,
        /// The next repaint makes a new frame.
        bump: AtomicBool,
        reload: Mutex<Option<ReloadReport>>,
        log: Mutex<Vec<CallLog>>,
        version: AtomicU64,
    }

    /// An engine that answers canned replies and records what it was asked.
    struct Fake(Arc<Script>);

    impl Fake {
        fn frame_now(&self) -> FrameRef {
            let version = self.0.version.load(Ordering::SeqCst);
            let shade = (version % 256) as u8;
            FrameRef { version, width: 2, height: 2, rgba: vec![shade; 16].into() }
        }
    }

    impl EngineApi for Fake {
        fn handle(&mut self, command: Command) -> Reply {
            self.0.commands.lock().expect("lock").push(command.clone());
            let version = self.0.version.load(Ordering::SeqCst);
            match command {
                Command::State => Reply::State(Box::new(StateView {
                    version,
                    reloads: 0,
                    scene: "mayor".into(),
                    theme: ThemeView::default(),
                    size: SizeView::default(),
                    locale: crate::api::Locale::En,
                    night: false,
                    simulate: false,
                    sass_disabled: false,
                    snapshot: UiStateSnapshot::default(),
                    local: None,
                    errors: vec![ErrorView { source: "t".into(), file: "a.css".into(), line: 1, message: "m".into() }],
                    log: Vec::new(),
                })),
                Command::Hitboxes => Reply::Hitboxes(vec![Hitbox {
                    tag: "button".into(),
                    id: String::new(),
                    class: "k".into(),
                    text: "Zones".into(),
                    rect: [1.0, 2.0, 3.0, 4.0],
                    actions: vec!["click={}".into()],
                }]),
                Command::Scenes => Reply::Scenes(vec![SceneInfo {
                    name: "mayor".into(),
                    aliases: vec!["city".into()],
                    title: "Mayor".into(),
                }]),
                Command::Frame => Reply::Frame(self.frame_now()),
                Command::Click(ClickTarget::Selector { selector }) if selector == ".missing" => {
                    Reply::Error(ApiError::not_found("nothing matches .missing"))
                }
                Command::Type(text) if text == "panic" => panic!("a test panic"),
                Command::Key(key) if key.key == "Pause" => {
                    std::thread::sleep(Duration::from_millis(600));
                    Reply::Outcome(Outcome { disposition: "ui", calls: Vec::new(), version })
                }
                _ => {
                    self.0.version.fetch_add(1, Ordering::SeqCst);
                    Reply::Outcome(Outcome { disposition: "ui", calls: Vec::new(), version: version + 1 })
                }
            }
        }

        fn step(&mut self, _dt: f32) -> bool {
            false
        }

        fn poll_watch(&mut self) -> Option<ReloadReport> {
            self.0.reload.lock().expect("lock").take()
        }

        fn repaint(&mut self) -> Option<FrameRef> {
            if self.0.bump.swap(false, Ordering::SeqCst) {
                self.0.version.fetch_add(1, Ordering::SeqCst);
            }
            Some(self.frame_now())
        }

        fn frame(&mut self) -> FrameRef {
            self.frame_now()
        }

        fn drain_log(&mut self) -> Vec<CallLog> {
            std::mem::take(&mut *self.0.log.lock().expect("lock"))
        }

        fn drain_errors(&mut self) -> Vec<String> {
            Vec::new()
        }

        fn scene_report(&self) -> SceneReport {
            SceneReport::default()
        }
    }

    fn quick() -> ServerConfig {
        ServerConfig {
            port: 0,
            heartbeat: Duration::from_millis(150),
            engine_timeout: Duration::from_millis(300),
            watch_every: Duration::from_millis(20),
            ..ServerConfig::default()
        }
    }

    fn start(config: ServerConfig) -> (Server, Arc<Script>) {
        let script = Arc::new(Script { version: AtomicU64::new(1), ..Script::default() });
        let engine = Fake(Arc::clone(&script));
        (Server::start(config, move || Ok(engine)).expect("it starts"), script)
    }

    /// A raw request; the reply's status, head and body.
    fn send(addr: SocketAddr, raw: &[u8]) -> (u16, String, Vec<u8>) {
        let mut client = TcpStream::connect(addr).expect("connect");
        client.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
        let _ = client.write_all(raw);
        let mut reply = Vec::new();
        let _ = client.read_to_end(&mut reply);
        split(&reply)
    }

    fn split(reply: &[u8]) -> (u16, String, Vec<u8>) {
        let end = reply.windows(4).position(|w| w == b"\r\n\r\n").map_or(reply.len(), |at| at + 4);
        let head = String::from_utf8_lossy(&reply[..end]).into_owned();
        let status = head.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0);
        (status, head, reply[end..].to_vec())
    }

    fn host(addr: SocketAddr) -> String {
        format!("127.0.0.1:{}", addr.port())
    }

    fn get(addr: SocketAddr, path: &str) -> (u16, String, Vec<u8>) {
        send(addr, format!("GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", host(addr)).as_bytes())
    }

    fn post(addr: SocketAddr, path: &str, body: &str) -> (u16, String, Vec<u8>) {
        let raw = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            host(addr),
            body.len()
        );
        send(addr, raw.as_bytes())
    }

    fn json_of(body: &[u8]) -> Value {
        serde_json::from_slice(body).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(body)))
    }

    /// Reads an event stream until `pattern` shows up or `within` passes; returns what was read.
    fn read_stream_until(stream: &mut TcpStream, pattern: &str, within: Duration) -> String {
        stream.set_read_timeout(Some(Duration::from_millis(50))).expect("timeout");
        let until = Instant::now() + within;
        let mut seen = Vec::new();
        let mut buf = [0_u8; 4096];
        while Instant::now() < until && !String::from_utf8_lossy(&seen).contains(pattern) {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => seen.extend_from_slice(&buf[..n]),
                Err(_) => {}
            }
        }
        String::from_utf8_lossy(&seen).into_owned()
    }

    fn open_events(addr: SocketAddr) -> TcpStream {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream.write_all(format!("GET /events HTTP/1.1\r\nHost: {}\r\n\r\n", host(addr)).as_bytes()).expect("write");
        stream
    }

    /// `--port 0` asks the system for a free port: the server reports the one it got, never `:0`.
    #[test]
    fn port_zero_reports_the_bound_port() {
        let (server, _) = start(quick());
        assert_ne!(server.addr().port(), 0);
        assert_eq!(server.url(), format!("http://127.0.0.1:{}", server.addr().port()));
        assert_eq!(get(server.addr(), "/api/scenes").0, 200);
    }

    #[test]
    fn default_bind_is_loopback() {
        let config = ServerConfig::default();
        assert_eq!(config.host, IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!((config.port, config.max_connections, config.max_sse), (DEFAULT_PORT, 64, 16));
        assert_eq!((config.heartbeat, config.engine_timeout), (Duration::from_secs(10), Duration::from_secs(10)));
        let (server, _) = start(quick());
        assert!(server.addr().ip().is_loopback());
        assert_eq!(exposure_warning(server.addr().ip(), 1), None);
        let warning = exposure_warning("0.0.0.0".parse().expect("ip"), 8791).expect("a warning");
        assert!(warning.contains("no authentication") && warning.contains("0.0.0.0:8791"), "{warning}");
    }

    /// A browser's preconnect (a socket that sends nothing) must not stall anyone else.
    #[test]
    fn idle_connection_does_not_block() {
        let (server, _) = start(quick());
        let _idle = TcpStream::connect(server.addr()).expect("connect");
        let started = Instant::now();
        assert_eq!(get(server.addr(), "/api/state").0, 200);
        assert!(started.elapsed() < Duration::from_secs(1), "answered in {:?}", started.elapsed());
    }

    /// A request line without an end is read only up to its cap: 414, and the next request is served.
    #[test]
    fn overlong_request_line_is_cut_off() {
        let (server, _) = start(quick());
        let (status, _, _) = send(server.addr(), &vec![b'A'; 64 * 1024]);
        assert_eq!(status, 414);
        assert_eq!(get(server.addr(), "/api/state").0, 200, "still serving");
    }

    #[test]
    fn headers_over_cap_are_431() {
        let (server, _) = start(quick());
        let big = format!(
            "GET /api/state HTTP/1.1\r\nHost: {}\r\nX-Big: {}\r\n\r\n",
            host(server.addr()),
            "b".repeat(17_000)
        );
        assert_eq!(send(server.addr(), big.as_bytes()).0, 431);
        let mut many = format!("GET /api/state HTTP/1.1\r\nHost: {}\r\n", host(server.addr()));
        for i in 0..70 {
            many.push_str(&format!("X-{i}: 1\r\n"));
        }
        many.push_str("\r\n");
        assert_eq!(send(server.addr(), many.as_bytes()).0, 431);
    }

    #[test]
    fn post_body_over_64k_is_413() {
        let (server, _) = start(quick());
        let body = format!("{{\"text\":\"{}\"}}", "a".repeat(70_000));
        let (status, _, reply) = post(server.addr(), "/api/type", &body);
        assert_eq!(status, 413, "{}", String::from_utf8_lossy(&reply));
        assert!(json_of(&reply)["error"].as_str().is_some_and(|e| e.contains("65536")));
    }

    #[test]
    fn post_without_length_is_411() {
        let (server, _) = start(quick());
        let raw = format!(
            "POST /api/type HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\r\n{{}}",
            host(server.addr())
        );
        assert_eq!(send(server.addr(), raw.as_bytes()).0, 411);
    }

    #[test]
    fn chunked_is_501() {
        let (server, _) = start(quick());
        let raw = format!(
            "POST /api/type HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{{}}\r\n0\r\n\r\n",
            host(server.addr())
        );
        assert_eq!(send(server.addr(), raw.as_bytes()).0, 501);
    }

    #[test]
    fn non_json_post_is_415() {
        let (server, _) = start(quick());
        let raw = format!(
            "POST /api/type HTTP/1.1\r\nHost: {}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nhi",
            host(server.addr())
        );
        assert_eq!(send(server.addr(), raw.as_bytes()).0, 415);
    }

    #[test]
    fn unknown_route_404_wrong_method_405() {
        let (server, _) = start(quick());
        assert_eq!(get(server.addr(), "/etc/passwd").0, 404);
        assert_eq!(get(server.addr(), "/api/../api/state").0, 404);
        let (status, head, _) = post(server.addr(), "/api/state", "{}");
        assert_eq!(status, 405);
        assert!(head.contains("Allow: GET\r\n"), "{head}");
        assert_eq!(get(server.addr(), "/api/click").0, 405);
        let raw = format!("DELETE /api/state HTTP/1.1\r\nHost: {}\r\n\r\n", host(server.addr()));
        assert_eq!(send(server.addr(), raw.as_bytes()).0, 405);
    }

    /// DNS rebinding: a page whose name was pointed at 127.0.0.1 still sends its own name as `Host`.
    #[test]
    fn foreign_host_is_421() {
        let (server, script) = start(quick());
        let raw = "POST /api/action HTTP/1.1\r\nHost: evil.example\r\nContent-Type: application/json\r\nContent-Length: 18\r\n\r\n{\"action\":\"reload\"}";
        assert_eq!(send(server.addr(), raw.as_bytes()).0, 421);
        let localhost = format!("GET /api/state HTTP/1.1\r\nHost: localhost:{}\r\n\r\n", server.addr().port());
        assert_eq!(send(server.addr(), localhost.as_bytes()).0, 200);
        assert!(!script.commands.lock().expect("lock").iter().any(|c| matches!(c, Command::Action(_))));
    }

    /// A page of another site may not post into the API, even with a right `Host`.
    #[test]
    fn cross_origin_post_is_403() {
        let (server, script) = start(quick());
        let body = r#"{"action":"reload"}"#;
        let raw = format!(
            "POST /api/action HTTP/1.1\r\nHost: {}\r\nOrigin: http://evil.example\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            host(server.addr()),
            body.len()
        );
        let (status, head, _) = send(server.addr(), raw.as_bytes());
        assert_eq!(status, 403);
        assert!(!head.to_ascii_lowercase().contains("access-control"), "{head}");
        assert!(script.commands.lock().expect("lock").is_empty(), "the engine never saw it");
        let same = raw.replace("http://evil.example", &format!("http://{}", host(server.addr())));
        assert_eq!(send(server.addr(), same.as_bytes()).0, 200);
    }

    #[test]
    fn connection_cap_gives_503() {
        let (server, _) = start(ServerConfig { max_connections: 3, ..quick() });
        let idle: Vec<TcpStream> = (0..3).map(|_| TcpStream::connect(server.addr()).expect("connect")).collect();
        std::thread::sleep(Duration::from_millis(100));
        let (status, _, body) = get(server.addr(), "/api/state");
        assert_eq!(status, 503, "{}", String::from_utf8_lossy(&body));
        drop(idle);
        let until = Instant::now() + Duration::from_secs(5);
        while get(server.addr(), "/api/state").0 != 200 {
            assert!(Instant::now() < until, "the slots came back");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn sse_cap_gives_503() {
        let (server, _) = start(ServerConfig { max_sse: 2, ..quick() });
        let mut first = open_events(server.addr());
        let mut second = open_events(server.addr());
        assert!(read_stream_until(&mut first, "event: frame", Duration::from_secs(2)).contains("200 OK"));
        assert!(read_stream_until(&mut second, "event: frame", Duration::from_secs(2)).contains("200 OK"));
        assert_eq!(get(server.addr(), "/events").0, 503);
        drop(first);
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let mut third = open_events(server.addr());
            let text = read_stream_until(&mut third, "\r\n\r\n", Duration::from_secs(2));
            if text.starts_with("HTTP/1.1 200") {
                break;
            }
            assert!(Instant::now() < until, "a hung-up reader frees its slot: {text}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn sse_streams_frame_events() {
        let (server, script) = start(quick());
        let mut events = open_events(server.addr());
        let head = read_stream_until(&mut events, "data: {\"version\":1}", Duration::from_secs(2));
        assert!(head.contains("Content-Type: text/event-stream"), "{head}");
        assert!(head.contains("event: frame\ndata: {\"version\":1}\n\n"), "the current frame at once: {head}");
        script.bump.store(true, Ordering::SeqCst);
        let started = Instant::now();
        let text = read_stream_until(&mut events, "data: {\"version\":2}", Duration::from_secs(2));
        assert!(text.contains("event: frame\ndata: {\"version\":2}\n\n"), "{text}");
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
    }

    #[test]
    fn sse_streams_reload_and_log_events() {
        let (server, script) = start(quick());
        let mut events = open_events(server.addr());
        read_stream_until(&mut events, "event: frame", Duration::from_secs(2));
        let error = ErrorView { source: "x".into(), file: "theme.scss".into(), line: 3, message: "bad".into() };
        *script.reload.lock().expect("lock") =
            Some(ReloadReport { reloads: 1, errors: vec![error], sass_disabled: false });
        script.log.lock().expect("lock").push(CallLog {
            name: "sim.setSpeed".into(),
            args: json!([3]),
            wired: true,
            effect: "speed 3".into(),
        });
        let text = read_stream_until(&mut events, "event: log", Duration::from_secs(2));
        assert!(
            text.contains("event: reload\ndata: {\"reloads\":1,\"errors\":[{\"source\":\"x\",\"file\":\"theme.scss\""),
            "{text}"
        );
        assert!(text.contains("event: log\ndata: {\"name\":\"sim.setSpeed\""), "{text}");
        let (status, _, _) = post(server.addr(), "/api/action", r#"{"action":"reload"}"#);
        assert_eq!(status, 200);
        let text = read_stream_until(&mut events, "event: reload", Duration::from_secs(2));
        assert!(text.contains("event: reload"), "a reload by hand is announced too: {text}");
    }

    #[test]
    fn sse_pings_when_idle() {
        let (server, _) = start(quick());
        let mut events = open_events(server.addr());
        let text = read_stream_until(&mut events, ": ping", Duration::from_secs(3));
        assert!(text.contains(": ping\n\n"), "{text}");
        assert!(text.contains("retry: 1000\n\n"), "{text}");
    }

    #[test]
    fn frame_etag_gives_304() {
        let (server, _) = start(quick());
        let (status, head, png) = get(server.addr(), "/api/frame.png");
        assert_eq!(status, 200);
        assert!(png.starts_with(b"\x89PNG"), "a PNG");
        assert!(head.contains("Content-Type: image/png\r\n") && head.contains("ETag: \"v1\"\r\n"), "{head}");
        let raw = format!(
            "GET /api/frame.png?v=1 HTTP/1.1\r\nHost: {}\r\nIf-None-Match: \"v1\"\r\n\r\n",
            host(server.addr())
        );
        let (status, _, body) = send(server.addr(), raw.as_bytes());
        assert_eq!((status, body.len()), (304, 0));
        assert_eq!(post(server.addr(), "/api/key", r#"{"key":"3"}"#).0, 200, "the fake bumps its version");
        let (status, head, _) = send(server.addr(), raw.as_bytes());
        assert_eq!(status, 200);
        assert!(head.contains("ETag: \"v2\""), "{head}");
    }

    #[test]
    fn api_action_rejects_unknown_fields() {
        let (server, script) = start(quick());
        let (status, _, body) = post(server.addr(), "/api/action", r#"{"action":"speed","value":1,"path":"/tmp"}"#);
        assert_eq!(status, 400);
        assert!(
            json_of(&body)["error"].as_str().is_some_and(|e| e.contains("path")),
            "{}",
            String::from_utf8_lossy(&body)
        );
        assert!(script.commands.lock().expect("lock").is_empty());
    }

    #[test]
    fn engine_timeout_gives_503() {
        let (server, _) = start(quick());
        let (status, _, body) = post(server.addr(), "/api/key", r#"{"key":"Pause"}"#);
        assert_eq!(status, 503);
        assert_eq!(json_of(&body)["error"], "the renderer is busy");
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(get(server.addr(), "/api/state").0, 200, "it answers again once free");
    }

    /// Every endpoint reaches the engine with the command its body names, and the answer comes back as JSON.
    #[test]
    fn api_routes_reach_the_engine() {
        let (server, script) = start(quick());
        let state = json_of(&get(server.addr(), "/api/state").2);
        assert_eq!((state["scene"].as_str(), state["sassDisabled"].as_bool()), (Some("mayor"), Some(false)));
        assert_eq!(state["errors"][0]["file"], "a.css");
        assert_eq!(json_of(&get(server.addr(), "/api/scenes").2)[0]["aliases"][0], "city");
        assert_eq!(json_of(&get(server.addr(), "/api/hitboxes").2)[0]["rect"], json!([1.0, 2.0, 3.0, 4.0]));
        let outcome = json_of(&post(server.addr(), "/api/click", r#"{"selector":"[data-speed=\"3\"]"}"#).2);
        assert_eq!(outcome["disposition"], "ui");
        let (status, _, body) = post(server.addr(), "/api/click", r#"{"selector":".missing"}"#);
        assert_eq!((status, json_of(&body)["error"].as_str()), (404, Some("nothing matches .missing")));
        assert_eq!(post(server.addr(), "/api/input", r#"[{"type":"move","x":1,"y":2},{"type":"leave"}]"#).0, 200);
        assert_eq!(post(server.addr(), "/api/type", r#"{"text":"45"}"#).0, 200);
        assert_eq!(post(server.addr(), "/api/action", r#"{"action":"scene","name":"region"}"#).0, 200);
        let commands = script.commands.lock().expect("lock").clone();
        assert!(commands.contains(&Command::Click(ClickTarget::Selector { selector: "[data-speed=\"3\"]".into() })));
        assert!(commands.contains(&Command::Type("45".into())));
        assert!(commands.contains(&Command::Action(ApiAction::Scene { name: "region".into() })));
    }

    #[test]
    fn the_page_carries_its_policy() {
        let (server, _) = start(quick());
        let (status, head, body) = get(server.addr(), "/");
        assert_eq!(status, 200);
        for header in
            ["Content-Security-Policy: default-src 'self'", "X-Frame-Options: DENY", "Cache-Control: no-store"]
        {
            assert!(head.contains(header), "{header} in {head}");
        }
        assert!(!head.to_ascii_lowercase().contains("access-control"));
        assert_eq!(body, routes::INSPECTOR.as_bytes());
    }

    /// A command that panics the engine answers 500, the error goes out as an event, and the server keeps serving.
    #[test]
    fn a_panicking_command_answers_500_and_the_server_survives() {
        let (server, _) = start(quick());
        let mut events = open_events(server.addr());
        read_stream_until(&mut events, "event: frame", Duration::from_secs(2));
        let (status, _, body) = post(server.addr(), "/api/type", r#"{"text":"panic"}"#);
        assert_eq!(status, 500);
        assert!(json_of(&body)["error"].as_str().is_some_and(|e| e.contains("a test panic")));
        let text = read_stream_until(&mut events, "event: error", Duration::from_secs(2));
        assert!(text.contains("event: error\ndata: {\"message\":\"the renderer stopped: a test panic\"}"), "{text}");
        assert_eq!(get(server.addr(), "/api/state").0, 200);
    }

    #[test]
    fn an_engine_that_cannot_start_is_reported() {
        let failed = Server::start(quick(), || Err::<Fake, _>("no theme".to_owned()));
        assert_eq!(failed.err(), Some("no theme".to_owned()));
        let panicked = Server::start(quick(), || -> Result<Fake, String> { panic!("boom") });
        assert!(panicked.err().is_some_and(|e| e.contains("boom")));
    }

    #[test]
    fn stopping_closes_streams_and_frees_the_port() {
        let (server, _) = start(quick());
        let addr = server.addr();
        let mut events = open_events(addr);
        read_stream_until(&mut events, "event: frame", Duration::from_secs(2));
        let started = Instant::now();
        server.stop();
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        events.set_read_timeout(Some(Duration::from_secs(3))).expect("timeout");
        let mut rest = Vec::new();
        let _ = events.read_to_end(&mut rest);
        assert!(TcpListener::bind(addr).is_ok(), "the port is free again");
    }
}
