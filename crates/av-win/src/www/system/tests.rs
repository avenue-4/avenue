use super::*;
use std::cell::Cell;

/// A target that keeps what it got.
#[derive(Default)]
struct Recorder {
    results: RefCell<Vec<(Job, bool, u64)>>,
    updates: RefCell<Vec<(Job, JobUpdate)>>,
    other: Cell<u32>,
}
impl MessageTarget2Interface for Recorder {
    fn do_message(&self, msg: &MessageRef) -> bool {
        match msg.get_type() {
            MSG_JOB_RESULT => {
                // SAFETY: the message comes from the system's notification senders and `job` is cloned inside DoMessage.
                let job = unsafe { job_from_message(&**msg) }.unwrap().clone();
                self.results.borrow_mut().push((job, msg.get_data(2) != 0, msg.get_data(1)));
            }
            MSG_JOB_UPDATE => {
                // SAFETY: the message comes from the system's notification senders and `job` is cloned inside DoMessage.
                let job = unsafe { job_from_message(&**msg) }.unwrap().clone();
                // SAFETY: data 2 of an update message is the address of a live `JobUpdate` (see the senders).
                let u = unsafe { *(msg.get_data(2) as *const JobUpdate) };
                self.updates.borrow_mut().push((job, u));
            }
            _ => self.other.set(self.other.get() + 1),
        }
        true
    }
}

struct Handler {
    accept: &'static str,
    init_ok: bool,
    body: Option<&'static [u8]>,
    inits: Cell<u32>,
    shutdowns: Cell<u32>,
}
impl Handler {
    fn new(accept: &'static str, init_ok: bool, body: Option<&'static [u8]>) -> Rc<Self> {
        Rc::new(Handler { accept, init_ok, body, inits: Cell::new(0), shutdowns: Cell::new(0) })
    }
}
impl URLHandler for Handler {
    fn init(&self) -> bool {
        self.inits.set(self.inits.get() + 1);
        self.init_ok
    }
    fn shutdown(&self) -> bool {
        self.shutdowns.set(self.shutdowns.get() + 1);
        true
    }
    fn test_url(&self, url: &URL) -> bool {
        url.get_scheme() == self.accept.as_bytes()
    }
    fn load_document(&self, _url: &URL, out: &mut Vec<u8>) -> bool {
        match self.body {
            Some(b) => {
                out.extend_from_slice(b);
                true
            }
            None => false,
        }
    }
}

fn tmpdir(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("sc4wwwsys_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    format!("{}/", d.display())
}

fn rec() -> (Rc<Recorder>, TargetRef) {
    let r = Rc::new(Recorder::default());
    (r.clone(), r as TargetRef)
}

#[test]
fn constructor_state() {
    let s = WWWSystem::new();
    assert_eq!(s.service_id(), SID_WWW_SYSTEM);
    assert_eq!(s.service_priority(), 0);
    assert!(!s.is_service_running());
    assert!(s.get_cookie_usage());
    assert!(!s.get_cache_usage());
    assert!(s.get_default_notification_target().is_none());
    assert_eq!(s.get_default_custom_data(), 0);
    assert_eq!(s.job_counts(), (0, 0));
    assert_eq!(s.get_network_file_cache().ref_count(), 1);
    assert_eq!(s.get_cookie_manager().ref_count(), 1);
    assert!(s.get_http_client().is_none() && s.get_ftp_client().is_none());
    assert_eq!(s.add_http_job_to_cache(&Job::default(), 0), 0);
    s.set_service_id(7);
    s.set_service_running(true);
    assert!(s.is_service_running());
    assert_eq!(s.service_id(), 7);
}

#[test]
fn query_interface_faces_and_refcount() {
    use framework::Object;
    use framework::object::RoleLookup;
    let s = WWWSystem::new();
    // Answers queries for only these four interface IDs and rejects any other.
    for iid in [0x287f_b697, 0x4522_94aa, 1, 0x449b_1912] {
        assert!(<WWWSystem as Object>::interface_ids().contains(&iid), "{iid:#x}");
    }
    assert!(!<WWWSystem as Object>::interface_ids().contains(&0x1234));
    assert!(s.clone().by_id(0x1234).is_none());
    // the typed faces are the object itself; SystemServiceInterface has none in the port
    let www = s.role::<dyn WWWSystemInterface>().expect("cIGZWWWSystem");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&www), Rc::as_ptr(&s)));
    assert!(s.role::<dyn framework::message2::MessageTarget2Interface>().is_some());
    assert!(s.clone().by_id(0x287f_b697).is_none());
    // Adding and releasing references updates the stored reference count.
    assert_eq!(s.ref_count(), 0);
    assert_eq!(s.add_ref(), 1);
    assert_eq!(s.release(), 0);
}

#[test]
fn init_post_init_shutdown_cycle() {
    let dir = tmpdir("cycle");
    let s = WWWSystem::new();
    assert!(s.shutdown());
    assert!(s.set_cache_directory(&dir));
    assert!(s.init());
    assert!(s.init());
    assert!(s.post_init());
    assert!(s.get_network_file_cache().is_initialized());
    assert!(s.get_cookie_manager().is_initialized());
    let h = Handler::new("sc4", true, Some(b"x"));
    assert!(s.add_url_handler(h.clone()));
    s.push_job(Job { id: 5, kind: 1, ..Job::default() });
    assert!(s.shutdown());
    assert_eq!(s.job_counts(), (0, 0));
    assert_eq!(s.url_handler_count(), 0);
    assert_eq!(h.shutdowns.get(), 1);
    assert!(!s.get_network_file_cache().is_initialized());
    assert!(!s.get_cookie_manager().is_initialized());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn set_cache_directory_sets_cookie_path_and_returns_the_caches_result() {
    let dir = tmpdir("setdir");
    let s = WWWSystem::new();
    let no_slash = dir.trim_end_matches('/').to_string();
    assert!(s.set_cache_directory(&no_slash));
    assert_eq!(s.get_cache_directory(), dir);
    assert_eq!(s.get_cookie_manager().get_cookie_data_file_path(), format!("{dir}CookieData.ini"));
    assert!(!s.set_cache_directory(""));
    assert_eq!(s.get_cookie_manager().get_cookie_data_file_path(), "CookieData.ini");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn usage_flags_and_defaults() {
    let s = WWWSystem::new();
    s.set_cookie_usage(false);
    s.set_cache_usage(true);
    assert!(!s.get_cookie_usage());
    assert!(s.get_cache_usage());
    s.set_default_custom_data(99);
    assert_eq!(s.get_default_custom_data(), 99);
    let (_r, t) = rec();
    s.set_default_notification_target(Some(t.clone()));
    assert!(s.get_default_notification_target().is_some());
    s.set_default_notification_target(None);
    assert!(s.get_default_notification_target().is_none());
}

#[test]
fn url_handler_add_remove() {
    let s = WWWSystem::new();
    let bad = Handler::new("x", false, None);
    assert!(!s.add_url_handler(bad.clone()));
    assert_eq!(s.url_handler_count(), 0);
    assert_eq!(bad.inits.get(), 1);
    let a = Handler::new("a", true, None);
    let b = Handler::new("b", true, None);
    assert!(s.add_url_handler(a.clone()));
    assert!(s.add_url_handler(b.clone()));
    assert_eq!(s.url_handler_count(), 2);
    let a_dyn: Rc<dyn URLHandler> = a.clone();
    s.remove_url_handler(&a_dyn);
    assert_eq!((s.url_handler_count(), a.shutdowns.get()), (1, 1));
    // not in the list: nothing happens
    s.remove_url_handler(&a_dyn);
    assert_eq!(a.shutdowns.get(), 1);
    s.remove_all_url_handlers();
    assert_eq!((s.url_handler_count(), b.shutdowns.get()), (0, 1));
}

#[test]
fn handler_serves_the_url_and_notifies() {
    let s = WWWSystem::new();
    s.add_url_handler(Handler::new("sc4", true, Some(b"<html>")));
    let (r, t) = rec();
    let id = s.load_document_str("sc4://html/page", Some(t), RAM_DATA_ALWAYS, 5, false);
    assert_eq!(id, 2);
    let res = r.results.borrow();
    assert_eq!(res.len(), 1);
    let (job, ok, face) = &res[0];
    assert!(*ok && job.success);
    assert_eq!((job.id, job.kind, job.percent, job.custom_data), (2, 0, 100, 5));
    assert_eq!(job.data, b"<html>");
    assert_eq!(job.url, b"sc4://html/page");
    assert_eq!(*face, s.www_face_handle());
}

#[test]
fn handler_failure_gives_percent_zero_and_uses_defaults() {
    let s = WWWSystem::new();
    s.add_url_handler(Handler::new("sc4", true, None));
    let (r, t) = rec();
    s.set_default_notification_target(Some(t));
    s.set_default_custom_data(77);
    let id = s.load_document_str("sc4://x/y", None, RAM_DATA_ALWAYS, 0, false);
    assert_eq!(id, 2);
    let res = r.results.borrow();
    assert!(!res[0].1);
    assert_eq!((res[0].0.percent, res[0].0.custom_data), (0, 77));
    drop(res);
    // job ids count up
    assert_eq!(s.load_document_str("sc4://x/z", None, RAM_DATA_ALWAYS, 0, false), 3);
}

#[test]
fn no_target_and_no_default_gives_zero() {
    let s = WWWSystem::new();
    s.add_url_handler(Handler::new("sc4", true, Some(b"")));
    assert_eq!(s.load_document_str("sc4://x/y", None, 0, 0, false), 0);
}

#[test]
fn network_urls_fail_like_the_original_offline() {
    let s = WWWSystem::new();
    let (r, t) = rec();
    for u in [
        "http://example.com/a.htm",
        "https://example.com/",
        "ftp://example.com/f",
        "news://srv/grp",
        "nntp://srv/grp",
        "mailto:a@b.c",
        "plain-name",
    ] {
        assert_eq!(s.load_document_str(u, Some(t.clone()), RAM_DATA_BY_MIME, 0, true), 0, "{u}");
    }
    assert!(r.results.borrow().is_empty());
    let url = URL::from_str("http://example.com/");
    assert_eq!(s.load_http_document(&url, None, 0, 0, false), 0);
    assert_eq!(s.load_ftp_document(&url, None, 0, 0), 0);
    assert_eq!(s.load_nntp_document(&url, None, 0, 0), 0);
}

#[test]
fn file_document_preferences() {
    let dir = tmpdir("file");
    std::fs::write(format!("{dir}a b.htm"), b"<b>hi</b>").unwrap();
    std::fs::write(format!("{dir}big.htm"), vec![b'x'; 500_000]).unwrap();
    let s = WWWSystem::new();
    let (r, t) = rec();
    // pref 0: the contents
    let url = format!("file://{dir}a%20b.htm");
    let id = s.load_document_str(&url, Some(t.clone()), RAM_DATA_ALWAYS, 0, false);
    assert_eq!(id, 2);
    {
        let res = r.results.borrow();
        assert_eq!(res[0].0.data, b"<b>hi</b>");
        assert_eq!((res[0].0.percent, res[0].0.success), (100, true));
    }
    // pref 1, big file: becomes 3, the path is the data, success
    let id = s.load_document_str(&format!("file://{dir}big.htm"), Some(t.clone()), RAM_DATA_SMALL, 0, false);
    assert_eq!(id, 3);
    {
        let res = r.results.borrow();
        assert_eq!(res[1].0.data, format!("{dir}big.htm").into_bytes());
        assert_eq!((res[1].0.ram_pref, res[1].0.percent), (RAM_DATA_FILE_ONLY, 100));
    }
    // pref 2 and above: the path, whatever the size
    let id = s.load_document_str(&url, Some(t.clone()), RAM_DATA_SMALLER, 0, false);
    assert_eq!(id, 4);
    assert_eq!(r.results.borrow()[2].0.data, format!("{dir}a b.htm").into_bytes());
    // pref 4: .htm goes to 1 (the contents), other extensions to 3 (the path)
    s.load_document_str(&url, Some(t.clone()), RAM_DATA_BY_MIME, 0, false);
    assert_eq!(r.results.borrow()[3].0.data, b"<b>hi</b>");
    std::fs::write(format!("{dir}c.dat"), b"zz").unwrap();
    s.load_document_str(&format!("file://{dir}c.dat"), Some(t.clone()), RAM_DATA_BY_MIME, 0, false);
    assert_eq!(r.results.borrow()[4].0.data, format!("{dir}c.dat").into_bytes());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_file_is_a_failed_result_with_job_id_zero() {
    let s = WWWSystem::new();
    let (r, t) = rec();
    let id = s.load_document_str("file:///definitely/not/here/nope.htm", Some(t), RAM_DATA_ALWAYS, 0, false);
    assert_eq!(id, 0);
    let res = r.results.borrow();
    assert_eq!(res.len(), 1);
    assert!(!res[0].1);
    assert_eq!((res[0].0.id, res[0].0.percent), (2, 0));
}

#[test]
fn ram_data_preference_from_mime_type() {
    let s = WWWSystem::new();
    for (u, want) in [
        ("http://h/a.HTML", 1),
        ("http://h/a.htm", 1),
        ("http://h/a.shtml", 1),
        ("http://h/a.asp", 1),
        ("http://h/a.plg", 1),
        ("http://h/a.gif", 3),
        ("http://h/a", 3),
        ("http://h/", 3),
    ] {
        assert_eq!(s.ram_data_preference_from_mime_type(&URL::from_str(u)), want, "{u}");
    }
}

#[test]
fn job_queries_and_cancel() {
    let s = WWWSystem::new();
    s.push_job(Job { id: 10, kind: 1, client_job_id: 100, ..Job::default() });
    s.push_job(Job { id: 11, kind: 3, client_job_id: 200, ..Job::default() });
    s.push_job(Job { id: 12, kind: 0, client_job_id: 300, ..Job::default() });
    s.push_file_job(Job { id: 20, kind: 0, ..Job::default() });
    assert_eq!(s.get_document_load_status(10), 2);
    assert_eq!(s.get_document_load_status(20), 2);
    assert_eq!(s.get_document_load_status(99), 0);
    assert_eq!(s.get_job(11).unwrap().client_job_id, 200);
    assert!(s.get_job(20).is_none());
    assert_eq!(s.http_client_job_id_from_www_system_job_id(10), 100);
    assert_eq!(s.http_client_job_id_from_www_system_job_id(11), 0);
    assert_eq!(s.http_client_job_id_from_www_system_job_id(99), 0);
    assert_eq!(s.ftp_client_job_id_from_www_system_job_id(11), 200);
    assert_eq!(s.ftp_client_job_id_from_www_system_job_id(10), 0);
    // kind 0 in the first list is skipped
    assert!(!s.cancel_document_load_request(12));
    assert!(s.cancel_document_load_request(10));
    assert!(s.cancel_document_load_request(11));
    assert!(s.cancel_document_load_request(20));
    assert!(!s.cancel_document_load_request(20));
    assert_eq!(s.job_counts(), (1, 0));
    s.push_file_job(Job { id: 21, ..Job::default() });
    assert_eq!(s.cancel_all_document_load_requests(), 2);
    assert_eq!(s.job_counts(), (0, 0));
}

#[test]
fn do_message_routes_by_type() {
    let s = WWWSystem::new();
    let m = StandardMessage::with_type(5);
    assert!(s.do_message_impl(&*m));
    let m = StandardMessage::with_type(MSG_HTTP_JOB_RESULT);
    assert!(s.do_message_impl(&*m));
    assert!(s.do_http_job_result_message(&*m));
    // update with no job: nothing sent, true
    let (r, t) = rec();
    let cj = ClientJobRef { job_id: 1 };
    let u = JobUpdate { valid: 1, word_4: 2, word_8: 3 };
    let m = StandardMessage::with_type(MSG_HTTP_JOB_UPDATE);
    m.set_data(3, &raw const cj as u64);
    m.set_data(2, &raw const u as u64);
    assert!(s.do_message_impl(&*m));
    assert!(r.updates.borrow().is_empty());
    s.push_job(Job { id: 9, kind: 1, client_job_id: 1, target: Some(t), ..Job::default() });
    assert!(s.do_message_impl(&*m));
    assert_eq!(r.updates.borrow().len(), 1);
    assert_eq!(r.updates.borrow()[0].1, u);
    assert_eq!(r.updates.borrow()[0].0.id, 9);
    // the FTP update does the same
    let m2 = StandardMessage::with_type(MSG_FTP_JOB_UPDATE);
    m2.set_data(3, &raw const cj as u64);
    m2.set_data(2, &raw const u as u64);
    assert!(s.do_message_impl(&*m2));
    assert_eq!(r.updates.borrow().len(), 2);
    // null id pointers are tolerated
    let m3 = StandardMessage::with_type(MSG_FTP_JOB_UPDATE);
    assert!(s.do_ftp_job_update_message(&*m3));
    let m4 = StandardMessage::with_type(MSG_HTTP_JOB_UPDATE);
    assert!(s.do_http_job_update_message(&*m4));
}

#[test]
fn update_for_a_job_without_a_target_is_dropped() {
    let s = WWWSystem::new();
    s.push_job(Job { id: 9, kind: 1, client_job_id: 4, ..Job::default() });
    let cj = ClientJobRef { job_id: 4 };
    let m = StandardMessage::with_type(MSG_HTTP_JOB_UPDATE);
    m.set_data(3, &raw const cj as u64);
    assert!(s.do_message_impl(&*m));
}

#[test]
fn ftp_result_failure_and_success() {
    let dir = tmpdir("ftp");
    std::fs::write(format!("{dir}got.txt"), b"hello").unwrap();
    let s = WWWSystem::new();
    let (r, t) = rec();
    let path = format!("{dir}got.txt").into_bytes();
    s.push_job(Job {
        id: 30,
        kind: 3,
        client_job_id: 7,
        target: Some(t.clone()),
        ram_pref: RAM_DATA_ALWAYS,
        ..Job::default()
    });
    let res = FTPClientJobResult { job_id: 7, data: path.clone() };
    // failure
    let m = StandardMessage::with_type(MSG_FTP_JOB_RESULT);
    m.set_data(3, &raw const res as u64);
    m.set_data(2, 0);
    assert!(s.do_message_impl(&*m));
    {
        let rs = r.results.borrow();
        assert_eq!(rs.len(), 1);
        assert!(!rs[0].1 && !rs[0].0.flag && rs[0].0.data.is_empty() && rs[0].0.percent == 0);
    }
    assert_eq!(s.job_counts().0, 0);
    // a second message finds no job
    assert!(s.do_message_impl(&*m));
    assert_eq!(r.results.borrow().len(), 1);
    // success, pref 0: the file is read
    s.push_job(Job {
        id: 31,
        kind: 3,
        client_job_id: 7,
        target: Some(t.clone()),
        ram_pref: RAM_DATA_ALWAYS,
        ..Job::default()
    });
    let m = StandardMessage::with_type(MSG_FTP_JOB_RESULT);
    m.set_data(3, &raw const res as u64);
    m.set_data(2, 1);
    s.do_message_impl(&*m);
    assert_eq!(r.results.borrow()[1].0.data, b"hello");
    assert!(r.results.borrow()[1].0.flag);
    // pref 3: the path stays the data
    s.push_job(Job {
        id: 32,
        kind: 3,
        client_job_id: 7,
        target: Some(t.clone()),
        ram_pref: RAM_DATA_FILE_ONLY,
        ..Job::default()
    });
    s.do_message_impl(&*m);
    assert_eq!(r.results.borrow()[2].0.data, path);
    assert_eq!(r.results.borrow()[2].0.percent, 100);
    // pref 2 with a file that does not exist keeps the path
    let res2 = FTPClientJobResult { job_id: 8, data: b"/no/such/file".to_vec() };
    s.push_job(Job {
        id: 33,
        kind: 3,
        client_job_id: 8,
        target: Some(t.clone()),
        ram_pref: RAM_DATA_SMALLER,
        ..Job::default()
    });
    let m = StandardMessage::with_type(MSG_FTP_JOB_RESULT);
    m.set_data(3, &raw const res2 as u64);
    m.set_data(2, 1);
    s.do_message_impl(&*m);
    assert_eq!(r.results.borrow()[3].0.data, b"/no/such/file");
    // a job without a target is only removed
    s.push_job(Job { id: 34, kind: 3, client_job_id: 9, ..Job::default() });
    let res3 = FTPClientJobResult { job_id: 9, data: vec![] };
    let m = StandardMessage::with_type(MSG_FTP_JOB_RESULT);
    m.set_data(3, &raw const res3 as u64);
    m.set_data(2, 1);
    s.do_message_impl(&*m);
    assert_eq!(r.results.borrow().len(), 4);
    assert_eq!(s.job_counts().0, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn notifications_carry_the_documented_fields() {
    let s = WWWSystem::new();
    let (r, t) = rec();
    let job = Job { id: 3, success: true, ..Job::default() };
    s.send_job_result_notification(&t, &job);
    let upd = JobUpdate { valid: 4, word_4: 5, word_8: 6 };
    s.send_job_update_notification(&t, &job, &upd);
    assert_eq!(r.results.borrow().len(), 1);
    assert!(r.results.borrow()[0].1);
    assert_eq!(r.updates.borrow()[0].1, upd);
    assert_eq!(r.other.get(), 0);
}

#[test]
fn visited_url_follows_the_cache() {
    let dir = tmpdir("visited");
    let s = WWWSystem::new();
    s.set_cache_directory(&dir);
    assert!(!s.is_visited_url("http://h/x"));
    let c = s.get_network_file_cache();
    c.set_time_for_test(Some(10));
    c.insert_entry("http://h/x", super::super::cache::NetworkFileCacheInfo { expires: 20, ..Default::default() });
    assert!(s.is_visited_url("http://h/x"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn interface_trait_delegates() {
    let s = WWWSystem::new();
    let face: &dyn WWWSystemInterface = &*s;
    assert_eq!(face.load_document(&URL::from_str("http://h/"), None, 0, 0, false), 0);
    assert!(!face.cancel_document_load_request(1));
    assert_eq!(face.get_document_load_status(1), 0);
    let m = StandardMessage::with_type(1);
    let mr: MessageRef = m;
    assert!(MessageTarget2Interface::do_message(&*s, &mr));
}
