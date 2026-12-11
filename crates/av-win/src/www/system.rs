//! The document loader behind the WWW window: it keeps the job lists, the URL handlers (the `sc4://` handler is served by the UI hook), the network file cache and the cookie manager, and loads `file:` documents itself.
//! Network transports are not implemented here. The HTTP, FTP and NNTP document loaders return 0, the HTTP and FTP client getters return `None`, and adding an HTTP job to the cache returns 0. The HTTP and FTP clients were Windows-only, so this build never opens a socket from this layer, and an `http:` request fails with no client behind it. No `ureq` or `URLSession` layer is added because there is nothing for it to serve.
//! The lists are not guarded by a lock. The port is single threaded (`Rc`/`RefCell`, like the message server it posts to). Messages carry pointers, as in `SetVoid3(job)`, valid while the receiver's `DoMessage` runs.

use std::cell::RefCell;
use std::rc::Rc;

use framework::message2::{Message2, MessageRef, MessageTarget2Interface, StandardMessage, TargetRef};
use framework::string::EngineString;

use super::cache::NetworkFileCache;
use super::cookie::{CookieManager, WWW_SYSTEM_COOKIE_DATA_INI_FILE_NAME};
use super::url::{URL, URL_TYPE_FILE, URL_TYPE_FTP, URL_TYPE_HTTP, URL_TYPE_NNTP};
use framework::cast::*;

/// Service ID 0x449b1939; priority 0.
pub const SID_WWW_SYSTEM: u32 = 0x449b_1939;
/// Interface ID of the WWW system interface.
pub const IID_IGZ_WWW_SYSTEM: u32 = 0x449b_1912;
/// Interface ID of the message target 2 interface.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID of the system service interface.
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287f_b697;
/// Object.
pub const IID_IGZ_UNKNOWN: u32 = 1;
/// Interface ID of the WWW system URL handler interface, implemented by the `sc4://` handler.
pub const IID_IGZ_WWW_SYSTEM_URL_HANDLER: u32 = 0xc49b_192c;

/// Message types dispatched by `DoMessage`: HTTP job result and update, and FTP job result and update.
pub const MSG_HTTP_JOB_RESULT: u32 = 2023420706;
pub const MSG_HTTP_JOB_UPDATE: u32 = 2023420707;
pub const MSG_FTP_JOB_RESULT: u32 = 0xc4ec_cd8c;
pub const MSG_FTP_JOB_UPDATE: u32 = 0xc4ec_cd8d;
/// What `SendJobResultNotification` / `SendJobUpdateNotification` send (1970635907, 1970635908).
pub const MSG_JOB_RESULT: u32 = 1970635907;
pub const MSG_JOB_UPDATE: u32 = 1970635908;

/// `RAMDataPreference` values as the loaders test them: 0 always keeps the data (any size); 1 keeps it when small; 2 keeps it when smaller still (FTP); 3 keeps the file name only; 4 decides from the MIME type (`GetRAMDataPreferenceFromMIMEType`).
pub const RAM_DATA_ALWAYS: u32 = 0;
pub const RAM_DATA_SMALL: u32 = 1;
pub const RAM_DATA_SMALLER: u32 = 2;
pub const RAM_DATA_FILE_ONLY: u32 = 3;
pub const RAM_DATA_BY_MIME: u32 = 4;

/// Job record, 0x88 bytes. Job ids (offset 0x0) count up from 2; the field at offset 0x38 starts at 1.
#[derive(Clone, Default)]
pub struct Job {
    /// The job id handed to the caller.
    pub id: u32,
    /// 0 for a handler or file, 1 and 2 for HTTP, 3 for FTP.
    pub kind: u32,
    /// The full URL, as a string.
    pub url: Vec<u8>,
    pub success: bool,
    /// The time at the request, from `time(0)`.
    pub time: u32,
    /// Percent done (0 or 100 here).
    pub percent: u32,
    /// The RAM data preference (`RAMDataPreference`).
    pub ram_pref: u32,
    pub flag: bool,
    /// The document, or for a "file only" preference, its path.
    pub data: Vec<u8>,
    /// The id the HTTP/FTP client gave the request.
    pub client_job_id: u32,
    /// The client's result (a pointer in the original).
    pub client_result: u64,
    /// The notification target, shared by reference counting.
    pub target: Option<TargetRef>,
    /// The caller's custom data.
    pub custom_data: u64,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("url", &String::from_utf8_lossy(&self.url))
            .field("success", &self.success)
            .field("percent", &self.percent)
            .field("ram_pref", &self.ram_pref)
            .field("flag", &self.flag)
            .field("data_len", &self.data.len())
            .field("client_job_id", &self.client_job_id)
            .field("has_target", &self.target.is_some())
            .finish_non_exhaustive()
    }
}

/// Job update record, 12 bytes: three words filled in by clients.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JobUpdate {
    pub valid: u32,
    pub word_4: u32,
    pub word_8: u32,
}

/// What an FTP result message points at: the client's job id first (`*GetVoid3()`), the data
/// the client received in the original's structure.
#[repr(C)]
pub struct FTPClientJobResult {
    pub job_id: u32,
    pub data: Vec<u8>,
}

/// What an HTTP/FTP update message points at as its job id (`*GetVoid3()`).
#[repr(C)]
pub struct ClientJobRef {
    pub job_id: u32,
}

/// The URL handler interface that the system calls: init, shutdown, `TestURL` and
/// `LoadDocument`. Cloning is handled by the `Rc`.
pub trait URLHandler {
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn test_url(&self, url: &URL) -> bool;
    fn load_document(&self, url: &URL, out: &mut Vec<u8>) -> bool;
}

/// The WWW system interface that `WinHTML` holds.
pub trait WWWSystemInterface {
    /// `LoadDocument(URL, target, preference, customData, force)`: the job id, 0 when
    /// nothing was started.
    fn load_document(&self, url: &URL, target: Option<TargetRef>, pref: u32, custom: u64, force: bool) -> u32;
    /// `CancelDocumentLoadRequest(unsigned int)`.
    fn cancel_document_load_request(&self, id: u32) -> bool;
    /// `GetDocumentLoadStatus(unsigned int)`.
    fn get_document_load_status(&self, id: u32) -> u32;
}
framework::interface_id!(dyn WWWSystemInterface = IID_IGZ_WWW_SYSTEM);

/// WWWSystem (sizeof 0xc0).
pub struct WWWSystem {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<WwwState>,
    default_target: RefCell<Option<TargetRef>>,
    /// The jobs the HTTP/FTP clients run.
    jobs: RefCell<Vec<Job>>,
    /// The second job list.
    file_jobs: RefCell<Vec<Job>>,
    /// The network file cache, shared by reference counting.
    network_file_cache: Rc<NetworkFileCache>,
    /// The cookie manager.
    cookie_manager: Rc<CookieManager>,
    /// A list of URL handlers.
    handlers: RefCell<Vec<Rc<dyn URLHandler>>>,
}

/// Plain-data state of [`WWWSystem`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct WwwState {
    /// The reference count. Kept as a real count (observable): the tests read it,
    /// and `AddSystemServices` in `avenue::app::services` adds and releases references to it.
    ref_count: u32,
    /// The service id.
    service_id: u32,
    /// Whether the service is running.
    running: bool,
    /// Whether Init has run.
    initialized: bool,
    /// The last job id given out (starts at 1).
    last_job_id: u32,
    default_custom_data: u64,
    cookie_usage: bool,
    cache_usage: bool,
}

impl WwwState {
    fn new() -> Self {
        Self {
            ref_count: 0,
            service_id: SID_WWW_SYSTEM,
            running: false,
            initialized: false,
            last_job_id: 1,
            default_custom_data: 0,
            cookie_usage: true,
            cache_usage: false,
        }
    }
}

impl WWWSystem {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&WwwState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut WwwState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

fn unix_now() -> u32 {
    // time(0) through the platform clock (framework::clock; fixed in deterministic mode).
    framework::clock::c_time().trunc::<u32>()
}

fn addr_eq_handler(a: &Rc<dyn URLHandler>, b: &Rc<dyn URLHandler>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

impl WWWSystem {
    /// Creates the system with service ID 0x449b1939 and priority 0, not initialized, last job id 1, no default target or data, empty job lists and handler list, cookie usage on and cache usage off. It creates a new network file cache and a new cookie manager, each reference-counted.
    pub fn new() -> Rc<Self> {
        let cache = Rc::new(NetworkFileCache::new());
        cache.add_ref();
        let cookies = Rc::new(CookieManager::new());
        cookies.add_ref();
        Rc::new(WWWSystem {
            st: RefCell::new(WwwState::new()),
            default_target: RefCell::new(None),
            jobs: RefCell::new(Vec::new()),
            file_jobs: RefCell::new(Vec::new()),
            network_file_cache: cache,
            cookie_manager: cookies,
            handlers: RefCell::new(Vec::new()),
        })
    }

    /// Service accessors: ID 0x449b1939, priority 0.
    pub fn service_id(&self) -> u32 {
        self.rd(|s| s.service_id)
    }
    pub fn set_service_id(&self, id: u32) {
        self.upd_with(id, |s, v| s.service_id = v);
    }
    pub fn service_priority(&self) -> i32 {
        0
    }
    pub fn is_service_running(&self) -> bool {
        self.rd(|s| s.running)
    }
    pub fn set_service_running(&self, r: bool) {
        self.upd_with(r, |s, v| s.running = v);
    }

    /// Adds a reference through the base service.
    pub fn add_ref(&self) -> u32 {
        self.upd_with(self.rd(|s| s.ref_count).wrapping_add(1), |s, v| s.ref_count = v);
        self.rd(|s| s.ref_count)
    }

    /// Releases a reference through the base service; the object is freed when the owner's last `Rc` is dropped.
    pub fn release(&self) -> u32 {
        let n = self.rd(|s| s.ref_count).saturating_sub(1);
        self.upd_with(n, |s, v| s.ref_count = v);
        n
    }

    pub fn ref_count(&self) -> u32 {
        self.rd(|s| s.ref_count)
    }

    /// Initializes the system once; later calls have no further effect.
    pub fn init(&self) -> bool {
        if self.rd(|s| s.initialized) {
            return true;
        }
        self.upd_with(true, |s, v| s.initialized = v);
        true
    }

    /// Runs the base initialization, then initializes the cache and the cookie manager.
    pub fn post_init(&self) -> bool {
        self.init();
        self.network_file_cache.init();
        self.cookie_manager.init();
        true
    }

    /// When initialized, cancels every request, shuts down and releases the URL handlers, and shuts down the cache and the cookie manager.
    pub fn shutdown(&self) -> bool {
        if !self.rd(|s| s.initialized) {
            return true;
        }
        self.cancel_all_document_load_requests();
        self.remove_all_url_handlers();
        self.network_file_cache.shutdown();
        self.cookie_manager.shutdown();
        self.upd_with(false, |s, v| s.initialized = v);
        true
    }

    /// Returns the cache directory.
    pub fn get_cache_directory(&self) -> String {
        self.network_file_cache.get_cache_directory()
    }

    /// Sets the cache directory. A copy of the path with a trailing '/' added when missing is used to give the cookie manager its data file, `CookieData.ini`. The cache receives the path as passed. Returns the cache's result.
    pub fn set_cache_directory(&self, dir: &str) -> bool {
        let mut d = dir.to_string();
        if !d.is_empty() && !d.ends_with('/') {
            d.push('/');
        }
        d.push_str(WWW_SYSTEM_COOKIE_DATA_INI_FILE_NAME);
        self.cookie_manager.set_cookie_data_file_path(&d);
        self.network_file_cache.set_cache_directory(dir)
    }

    /// Returns whether cookies are used.
    pub fn get_cookie_usage(&self) -> bool {
        self.rd(|s| s.cookie_usage)
    }
    /// Sets whether cookies are used.
    pub fn set_cookie_usage(&self, b: bool) {
        self.upd_with(b, |s, v| s.cookie_usage = v);
    }
    /// Returns whether the cache is used.
    pub fn get_cache_usage(&self) -> bool {
        self.rd(|s| s.cache_usage)
    }
    /// Sets whether the cache is used.
    pub fn set_cache_usage(&self, b: bool) {
        self.upd_with(b, |s, v| s.cache_usage = v);
    }

    /// Dispatches by message type: HTTP job update (0x789af323), HTTP job result (0x789af322), FTP job update (0xc4eccd8d) and FTP job result (0xc4eccd8c) go to their handlers. Any other message returns true.
    pub fn do_message_impl(&self, msg: &dyn Message2) -> bool {
        match msg.get_type() {
            MSG_FTP_JOB_UPDATE => self.do_ftp_job_update_message(msg),
            MSG_HTTP_JOB_UPDATE => self.do_http_job_update_message(msg),
            MSG_FTP_JOB_RESULT => self.do_ftp_job_result_message(msg),
            MSG_HTTP_JOB_RESULT => self.do_http_job_result_message(msg),
            _ => true,
        }
    }

    /// The update the two Update handlers share: the message's Void3 points at the client's job
    /// id; the job of the `jobs` list with that client id and a target gets a job update
    /// notification sent to its target, with a copy of Void2's `JobUpdate`.
    fn forward_job_update(&self, id: u32, msg: &dyn Message2) {
        let found = self.jobs.borrow().iter().find(|j| j.client_job_id == id).cloned();
        let Some(job) = found else { return };
        let Some(target) = job.target.clone() else { return };
        let p = msg.get_data(2) as *const JobUpdate;
        if p.is_null() {
            return;
        }
        // SAFETY: the sender of the message keeps the JobUpdate alive while DoMessage runs (the
        // original passes the same raw pointer).
        let upd = unsafe { *p };
        self.send_job_update_notification(&target, &job, &upd);
    }

    /// Handles an HTTP job update message; a null job pointer here returns true.
    pub fn do_http_job_update_message(&self, msg: &dyn Message2) -> bool {
        let p = msg.get_data(3) as *const ClientJobRef;
        if p.is_null() {
            return true;
        }
        // SAFETY: see forward_job_update; the first field is the client job id.
        let id = unsafe { (*p).job_id };
        self.forward_job_update(id, msg);
        true
    }

    /// Handles an HTTP job result message; always returns true.
    pub fn do_http_job_result_message(&self, _msg: &dyn Message2) -> bool {
        true
    }

    /// Handles an FTP job update message. A null job pointer returns true; otherwise it is handled as the HTTP update is.
    pub fn do_ftp_job_update_message(&self, msg: &dyn Message2) -> bool {
        let p = msg.get_data(3) as *const ClientJobRef;
        if p.is_null() {
            return true;
        }
        // SAFETY: see forward_job_update.
        let id = unsafe { (*p).job_id };
        self.forward_job_update(id, msg);
        true
    }

    /// Handles an FTP job result message. The job in the list whose client ID matches the message's is removed. With a target: failure (Data2 = 0) leaves success, percent and the flag at 0 and the data empty; success sets them to 1, 100 and 1 and takes the client's data. Unless the preference is 3, the data is then treated as a file path and read when its size is under the preference's limit (always for 0, under 2000000 for 1, under 500000 for 2). An unreadable file keeps the path as data; a readable one clears the flag. The result is sent via `SendJobResultNotification`. Always returns true.
    pub fn do_ftp_job_result_message(&self, msg: &dyn Message2) -> bool {
        let p = msg.get_data(3) as *const FTPClientJobResult;
        let ok = msg.get_data(2) != 0;
        if p.is_null() {
            return true;
        }
        // SAFETY: see forward_job_update.
        let res = unsafe { &*p };
        let taken = {
            let mut jobs = self.jobs.borrow_mut();
            jobs.iter().position(|j| j.client_job_id == res.job_id).map(|i| jobs.remove(i))
        };
        let Some(mut job) = taken else { return true };
        let Some(target) = job.target.clone() else { return true };
        if ok {
            job.success = true;
            job.percent = 100;
            job.flag = true;
            job.data = res.data.clone();
            job.client_result = p as u64;
            if job.ram_pref != RAM_DATA_FILE_ONLY {
                let path = String::from_utf8_lossy(&job.data).into_owned();
                if let Ok(bytes) = std::fs::read(&path) {
                    let len = bytes.len();
                    let pref = job.ram_pref;
                    if pref == RAM_DATA_ALWAYS
                        || (len <= 1_999_999 && pref == RAM_DATA_SMALL)
                        || (len <= 499_999 && pref == RAM_DATA_SMALLER)
                    {
                        job.data = bytes;
                    }
                }
            }
        } else {
            job.success = false;
            job.percent = 0;
            job.flag = false;
            job.data.clear();
            job.client_result = p as u64;
        }
        self.send_job_result_notification(&target, &job);
        true
    }

    /// The pointer `SetVoid1` puts in the notification: this+8, the WWWSystemInterface face.
    pub fn www_face_handle(&self) -> u64 {
        (std::ptr::from_ref::<Self>(self) as u64).wrapping_add(8)
    }

    /// Sends a job result notification: a standard message of type 1970635907 with Void1 set to the system's own pointer, Data2 = (job.success != 0) and Void3 = the job, delivered through the target's `DoMessage`.
    pub fn send_job_result_notification(&self, target: &TargetRef, job: &Job) {
        let m = StandardMessage::with_type(MSG_JOB_RESULT);
        m.set_data(1, self.www_face_handle());
        m.set_data(2, u64::from(job.success));
        m.set_data(3, std::ptr::from_ref::<Job>(job) as u64);
        let m: MessageRef = m;
        target.do_message(&m);
    }

    /// Sends a job update notification: a message of type 1970635908 with Void1 set to the system's own pointer, Void2 = the update and Void3 = the job.
    pub fn send_job_update_notification(&self, target: &TargetRef, job: &Job, update: &JobUpdate) {
        let m = StandardMessage::with_type(MSG_JOB_UPDATE);
        m.set_data(1, self.www_face_handle());
        m.set_data(2, std::ptr::from_ref::<JobUpdate>(update) as u64);
        m.set_data(3, std::ptr::from_ref::<Job>(job) as u64);
        let m: MessageRef = m;
        target.do_message(&m);
    }

    /// Adding an HTTP job to the cache is not supported here; returns 0.
    pub fn add_http_job_to_cache(&self, _job: &Job, _data: u64) -> i32 {
        0
    }

    /// Sets the default notification target. The new target gets a reference and the old one is released.
    pub fn set_default_notification_target(&self, t: Option<TargetRef>) {
        *self.default_target.borrow_mut() = t;
    }
    /// Returns the default notification target.
    pub fn get_default_notification_target(&self) -> Option<TargetRef> {
        self.default_target.borrow().clone()
    }
    /// Sets the default custom data pointer.
    pub fn set_default_custom_data(&self, d: u64) {
        self.upd_with(d, |s, v| s.default_custom_data = v);
    }
    /// Returns the default custom data pointer.
    pub fn get_default_custom_data(&self) -> u64 {
        self.rd(|s| s.default_custom_data)
    }

    /// Adds a URL handler: it takes a reference and is initialized. If initialization fails, the reference is released and false is returned; otherwise the handler is appended to the list.
    pub fn add_url_handler(&self, h: Rc<dyn URLHandler>) -> bool {
        if !h.init() {
            return false;
        }
        self.handlers.borrow_mut().push(h);
        true
    }

    /// Removes the first list entry holding the handler, then shuts the handler down and releases it. A handler not in the list is left alone.
    pub fn remove_url_handler(&self, h: &Rc<dyn URLHandler>) {
        let pos = self.handlers.borrow().iter().position(|x| addr_eq_handler(x, h));
        let Some(pos) = pos else { return };
        let node = self.handlers.borrow_mut().remove(pos);
        node.shutdown();
    }

    /// Shuts down and releases each URL handler, then empties the list.
    pub fn remove_all_url_handlers(&self) {
        let all: Vec<_> = self.handlers.borrow_mut().drain(..).collect();
        for h in all {
            h.shutdown();
        }
    }

    /// Handlers in the list (for the tests).
    pub fn url_handler_count(&self) -> usize {
        self.handlers.borrow().len()
    }

    /// Returns no HTTP client; always `None`.
    pub fn get_http_client(&self) -> Option<()> {
        None
    }
    /// Returns no FTP client; always `None`.
    pub fn get_ftp_client(&self) -> Option<()> {
        None
    }
    pub fn get_network_file_cache(&self) -> Rc<NetworkFileCache> {
        self.network_file_cache.clone()
    }
    pub fn get_cookie_manager(&self) -> Rc<CookieManager> {
        self.cookie_manager.clone()
    }

    /// Takes a string URL, converts it to an `URL`, and loads it through the URL overload.
    pub fn load_document_str(&self, url: &str, target: Option<TargetRef>, pref: u32, custom: u64, force: bool) -> u32 {
        let u = URL::from_str(url);
        self.load_document_url(&u, target, pref, custom, force)
    }

    /// Without a target, the default target is used (none is 0). A zero custom value becomes the default custom data, and preference 4 is resolved from the MIME type.
    /// The first URL handler whose `TestURL` accepts the URL serves it: a job with the next id, the current time and handler kind 0 is loaded through that handler's `LoadDocument`, sent to the target as a result (success, percent 0 or 100), and its id is returned.
    /// Otherwise the URL type decides: 2 HTTP (`load_http_document`), 4 file (`load_file_document`), 5 FTP, 7 NNTP. Any other type gives 0.
    pub fn load_document_url(&self, url: &URL, target: Option<TargetRef>, pref: u32, custom: u64, force: bool) -> u32 {
        let mut pref = pref;
        let Some(target) = target.or_else(|| self.default_target.borrow().clone()) else { return 0 };
        let custom = if custom == 0 { self.rd(|s| s.default_custom_data) } else { custom };
        if pref == RAM_DATA_BY_MIME {
            pref = self.ram_data_preference_from_mime_type(url);
        }
        let handlers: Vec<_> = self.handlers.borrow().clone();
        for h in handlers {
            if h.test_url(url) {
                let id = self.next_job_id();
                let mut job = Job {
                    id,
                    kind: 0,
                    url: url.get_full_url(),
                    time: unix_now(),
                    ram_pref: pref,
                    target: Some(target.clone()),
                    custom_data: custom,
                    ..Job::default()
                };
                let ok = h.load_document(url, &mut job.data);
                job.success = ok;
                job.percent = if ok { 100 } else { 0 };
                self.send_job_result_notification(&target, &job);
                return id;
            }
        }
        match url.get_url_type() {
            URL_TYPE_HTTP => self.load_http_document(url, Some(target), pref, custom, force).cast_unsigned(),
            URL_TYPE_FILE => self.load_file_document(url, Some(target), pref, custom),
            URL_TYPE_FTP => self.load_ftp_document(url, Some(target), pref, custom).cast_unsigned(),
            URL_TYPE_NNTP => self.load_nntp_document(url, Some(target), pref, custom).cast_unsigned(),
            _ => 0,
        }
    }

    /// Returns the data of a document served by a URL handler: the first handler whose `TestURL` accepts the URL loads it.
    /// Unlike image jobs in an HTML document, which receive this data in a job result message, the document loads its images when `set_image_loader` is set, so it asks for the data directly.
    /// Returns false when no handler accepts the URL or the load fails.
    pub fn load_handler_document(&self, url: &URL, out: &mut Vec<u8>) -> bool {
        let handlers: Vec<_> = self.handlers.borrow().clone();
        for h in handlers {
            if h.test_url(url) {
                return h.load_document(url, out);
            }
        }
        false
    }

    /// Takes the next job id under the lock, incrementing `last_job_id`.
    fn next_job_id(&self) -> u32 {
        let n = self.rd(|s| s.last_job_id).wrapping_add(1);
        self.upd_with(n, |s, v| s.last_job_id = v);
        n
    }

    /// The preference starts at 3. If the lower-cased extension of the absolute path is ".html", ".htm", ".shtml", ".asp" or ".plg", it becomes 1.
    pub fn ram_data_preference_from_mime_type(&self, url: &URL) -> u32 {
        let mut pref = RAM_DATA_FILE_ONLY;
        let path = EngineString::from_str(&String::from_utf8_lossy(&url.get_absolute_path()));
        let mut ext = EngineString::new();
        if framework::file::get_path_extension(&path, &mut ext) {
            ext.make_lower();
            if matches!(ext.as_str(), ".html" | ".htm" | ".shtml" | ".asp" | ".plg") {
                pref = RAM_DATA_SMALL;
            }
        }
        pref
    }

    /// With no target, nothing happens and 0 is returned. Otherwise a job id is taken and the absolute path is decoded to a local path.
    /// If that file does not exist, the bare file name (with extension) is tried. If that also fails, the result is a failure (success 0, percent 0) and 0 is returned.
    /// For an existing file, preference 0 or 1 opens and reads it. An open failure, a file over 499999 bytes with preference 1 (which becomes 3), or a preference of 2 or more gives the file's path as the data, with success and 100%. A failed read gives success 0.
    /// The result is sent to the target and the job id is returned.
    pub fn load_file_document(&self, url: &URL, target: Option<TargetRef>, pref: u32, custom: u64) -> u32 {
        let Some(target) = target else { return 0 };
        let id = self.next_job_id();
        let mut job = Job {
            id,
            kind: 0,
            url: url.get_full_url(),
            time: unix_now(),
            ram_pref: pref,
            target: Some(target.clone()),
            custom_data: custom,
            ..Job::default()
        };
        let mut pref = pref;
        let abs = url.get_absolute_path();
        let mut local = String::from_utf8_lossy(&URL::convert_path_from_url_to_local_form(&abs)).into_owned();
        let mut ret = id;
        let (success, percent);
        let mut found = std::path::Path::new(&local).exists();
        if !found {
            let mut name = EngineString::new();
            framework::file::get_path_name(&EngineString::from_str(&local), &mut name, true);
            local = name.as_str().to_string();
            found = std::path::Path::new(&local).exists();
        }
        if !found {
            success = false;
            percent = 0;
            ret = 0;
        } else if pref <= RAM_DATA_SMALL {
            match std::fs::read(&local) {
                Err(_) => {
                    job.data = local.clone().into_bytes();
                    success = true;
                    percent = 100;
                }
                Ok(bytes) => {
                    let mut ok = true;
                    if pref != RAM_DATA_ALWAYS && bytes.len() > 499_999 {
                        pref = RAM_DATA_FILE_ONLY;
                        ok = false;
                        ret = 0;
                    } else {
                        job.data = bytes;
                    }
                    if pref >= RAM_DATA_SMALLER {
                        job.data = local.clone().into_bytes();
                        ret = id;
                        success = true;
                        percent = 100;
                    } else {
                        success = ok;
                        percent = if ok { 100 } else { 0 };
                    }
                }
            }
        } else {
            job.data = local.clone().into_bytes();
            success = true;
            percent = 100;
        }
        job.ram_pref = pref;
        job.success = success;
        job.percent = percent;
        self.send_job_result_notification(&target, &job);
        ret
    }

    /// Always returns 0.
    pub fn load_http_document(
        &self,
        _url: &URL,
        _target: Option<TargetRef>,
        _pref: u32,
        _custom: u64,
        _force: bool,
    ) -> i32 {
        0
    }
    /// Always returns 0.
    pub fn load_ftp_document(&self, _url: &URL, _target: Option<TargetRef>, _pref: u32, _custom: u64) -> i32 {
        0
    }
    /// Always returns 0.
    pub fn load_nntp_document(&self, _url: &URL, _target: Option<TargetRef>, _pref: u32, _custom: u64) -> i32 {
        0
    }

    /// Returns 2 when a job in either list has the id, otherwise 0.
    pub fn get_document_load_status(&self, id: u32) -> u32 {
        if self.jobs.borrow().iter().any(|j| j.id == id) || self.file_jobs.borrow().iter().any(|j| j.id == id) {
            2
        } else {
            0
        }
    }

    /// Returns a copy of the job with the id from the first list that contains it, or None.
    pub fn get_job(&self, id: u32) -> Option<Job> {
        self.jobs.borrow().iter().find(|j| j.id == id).cloned()
    }

    /// Returns the client id of a kind 1 or 2 job with this id, otherwise 0.
    pub fn http_client_job_id_from_www_system_job_id(&self, id: u32) -> u32 {
        match self.get_job(id) {
            Some(j) if (1..=2).contains(&j.kind) => j.client_job_id,
            _ => 0,
        }
    }

    /// Returns the client id of a kind 3 job with this id, otherwise 0.
    pub fn ftp_client_job_id_from_www_system_job_id(&self, id: u32) -> u32 {
        match self.get_job(id) {
            Some(j) if j.kind == 3 => j.client_job_id,
            _ => 0,
        }
    }

    /// Looks in the first list for a job with the id and kind 1, 2 or 3 and erases it. Kind 0 jobs are skipped.
    /// If none is erased, the job with the id in the second list is erased. Returns true if one was erased.
    pub fn cancel_document_load_request(&self, id: u32) -> bool {
        {
            let mut jobs = self.jobs.borrow_mut();
            if let Some(i) = jobs.iter().position(|j| j.id == id && (1..=3).contains(&j.kind)) {
                jobs.remove(i);
                return true;
            }
        }
        let mut fj = self.file_jobs.borrow_mut();
        if let Some(i) = fj.iter().position(|j| j.id == id) {
            fj.remove(i);
            return true;
        }
        false
    }

    /// Collects every job id from both lists and cancels each via `cancel_document_load_request`, then clears both lists. Returns the number of ids collected.
    pub fn cancel_all_document_load_requests(&self) -> u32 {
        let mut ids: Vec<u32> = self.jobs.borrow().iter().map(|j| j.id).collect();
        ids.extend(self.file_jobs.borrow().iter().map(|j| j.id));
        for id in &ids {
            self.cancel_document_load_request(*id);
        }
        self.jobs.borrow_mut().clear();
        self.file_jobs.borrow_mut().clear();
        ids.len().trunc::<u32>()
    }

    /// Returns whether the cache has cached data present for the URL. The cache is never absent.
    pub fn is_visited_url(&self, url: &str) -> bool {
        self.network_file_cache.is_cached_data_present(url)
    }

    /// Puts a job in the `jobs` list (what the HTTP/FTP clients' requests would do).
    pub fn push_job(&self, j: Job) {
        self.jobs.borrow_mut().push(j);
    }
    /// Puts a job in the `file_jobs` list.
    pub fn push_file_job(&self, j: Job) {
        self.file_jobs.borrow_mut().push(j);
    }
    /// Jobs in the two lists, for the tests.
    pub fn job_counts(&self) -> (usize, usize) {
        (self.jobs.borrow().len(), self.file_jobs.borrow().len())
    }
}

impl MessageTarget2Interface for WWWSystem {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(&**msg)
    }
}

impl WWWSystemInterface for WWWSystem {
    fn load_document(&self, url: &URL, target: Option<TargetRef>, pref: u32, custom: u64, force: bool) -> u32 {
        self.load_document_url(url, target, pref, custom, force)
    }
    fn cancel_document_load_request(&self, id: u32) -> bool {
        WWWSystem::cancel_document_load_request(self, id)
    }
    fn get_document_load_status(&self, id: u32) -> u32 {
        WWWSystem::get_document_load_status(self, id)
    }
}

/// Shuts the system down, releases the cache, cookie manager and default target, and clears the job lists. The members are dropped afterwards.
impl Drop for WWWSystem {
    fn drop(&mut self) {
        self.shutdown();
        self.network_file_cache.release();
        self.cookie_manager.release();
    }
}

/// The `Object` face handed out by `GetSystemService`: `query_interface`, `add_ref` and `release`. The reference count is the one kept by [`WWWSystem::add_ref`].
/// Interface id 0x287fb697 returns the first face, 0x452294aa returns this, and 1 and 0x449b1912 return the second face.
/// The typed face is the `Rc` whose clone is the reference, so it does not change the count. Callers that need an `AddRef` call [`WWWSystem::add_ref`].
impl framework::Object for WWWSystem {
    // The interface lookup in its compare order (tools/sc4skel.py WWWSystem --faces).
    // The service interface has no face here: the service methods are WWWSystem's own,
    // and framework::system_service::SystemServiceInterface takes `&mut self`, which a shared object
    // cannot hand out.
    framework::interfaces! { WWWSystem {
        dyn framework::Object,
        dyn WWWSystemInterface,
        dyn framework::message2::MessageTarget2Interface,
        id IID_IGZ_SYSTEM_SERVICE => |_o| None::<framework::DynObj>,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => WWWSystem::add_ref(self),
            framework::refcount::Op::Release => WWWSystem::release(self),
            framework::refcount::Op::Get => WWWSystem::ref_count(self),
        }
    }
}

/// The job a result/update message carries in Void3.
///
/// # Safety
/// The message must come from [`WWWSystem::send_job_result_notification`] /
/// [`WWWSystem::send_job_update_notification`] and the job still be alive (inside `DoMessage`).
pub unsafe fn job_from_message<'a>(msg: &dyn Message2) -> Option<&'a Job> {
    let p = msg.get_data(3) as *const Job;
    // SAFETY: `p` is non-null here and, by this fn's contract, the job pointer the sender stored in Void3, alive during DoMessage.
    if p.is_null() { None } else { Some(unsafe { &*p }) }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WwwState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = WwwState::new();
        assert_eq!(s.ref_count, 0);
        assert_eq!(s.service_id, SID_WWW_SYSTEM);
        assert!(!s.running && !s.initialized);
        assert_eq!(s.last_job_id, 1);
        assert_eq!(s.default_custom_data, 0);
        assert!(s.cookie_usage);
        assert!(!s.cache_usage);
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let w = WWWSystem::new();
        assert!(w.init());
        assert!(w.rd(|s| s.initialized));
        w.set_cache_usage(true);
        assert!(w.get_cache_usage());
        w.set_default_custom_data(77);
        assert_eq!(w.get_default_custom_data(), 77);
        assert_eq!(w.add_ref(), 1);
        assert!(w.shutdown());
        assert!(!w.rd(|s| s.initialized));
    }
}
