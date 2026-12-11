use super::*;
use std::fmt::Write as _;

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("sc4ck_{}_{}", name, std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    format!("{}/CookieData.ini", d.display())
}

fn ck(text: &str, expires: u32) -> CookieData {
    CookieData { text: text.into(), expires, ..Default::default() }
}

#[test]
fn constructor_and_refcount() {
    let m = CookieManager::new();
    assert_eq!(m.get_cookie_data_file_path(), "CookieData.ini");
    assert_eq!(m.max_cookies.get(), 16384);
    assert!(!m.is_initialized());
    assert_eq!(m.add_ref(), 1);
    assert_eq!(m.add_ref(), 2);
    assert_eq!(m.release(), 1);
    assert_eq!(m.release(), 0);
}

#[test]
fn init_reads_only_when_empty_and_shutdown_writes_and_clears() {
    let path = tmp("init");
    let _ = std::fs::remove_file(&path);
    let m = CookieManager::new();
    m.set_time_for_test(Some(100));
    *m.path.borrow_mut() = path.clone();
    assert!(m.init());
    assert!(m.is_initialized());
    assert!(m.init());
    m.push_cookie(ck("a=1", 200));
    m.push_cookie(ck("b=2", SESSION_COOKIE_EXPIRES));
    m.push_cookie(ck("c=3", 150));
    assert!(m.shutdown());
    assert!(!m.is_initialized());
    assert!(m.cookies().is_empty());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("CookieData00000 = a=1"), "{text}");
    assert!(text.contains("CookieData00001 = c=3"), "{text}");
    assert!(!text.contains("b=2"));
    assert!(m.shutdown());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn write_without_cookies_only_removes_the_file() {
    let path = tmp("empty");
    std::fs::write(&path, b"[CookieData]\n").unwrap();
    let m = CookieManager::new();
    *m.path.borrow_mut() = path.clone();
    assert!(m.write_cookie_data_file());
    assert!(!Path::new(&path).exists());
    assert!(m.clear_cookie_data_file());
}

#[test]
fn remove_expired_keeps_session_cookies() {
    let m = CookieManager::new();
    m.set_time_for_test(Some(100));
    m.push_cookie(ck("old", 50));
    m.push_cookie(ck("session", SESSION_COOKIE_EXPIRES));
    m.push_cookie(ck("fresh", 500));
    m.push_cookie(ck("edge", 100));
    assert_eq!(m.remove_expired_cookies(), 1);
    let names: Vec<_> = m.cookies().into_iter().map(|c| c.text).collect();
    assert_eq!(names, ["session", "fresh", "edge"]);
    assert!(m.remove_all_cookies());
    assert!(m.cookies().is_empty());
    assert_eq!(m.remove_expired_cookies(), 0);
}

#[test]
fn set_path_changes_only_when_different_and_clears_the_jar() {
    let path = tmp("setpath");
    let _ = std::fs::remove_file(&path);
    let m = CookieManager::new();
    m.push_cookie(ck("x=1", 10));
    assert!(m.set_cookie_data_file_path("CookieData.ini"));
    assert_eq!(m.cookies().len(), 1);
    assert!(m.set_cookie_data_file_path(&path));
    assert_eq!(m.get_cookie_data_file_path(), path);
    assert!(m.cookies().is_empty());
}

#[test]
fn encrypt_and_decrypt_are_copies() {
    assert_eq!(CookieManager::encrypt_string(b"abc"), b"abc");
    assert_eq!(CookieManager::decrypt_string(b"abc"), b"abc");
}

fn mgr() -> CookieManager {
    let m = CookieManager::new();
    m.set_time_for_test(Some(1000));
    m
}

fn parsed(text: &str, url: Option<&str>) -> CookieData {
    let m = mgr();
    let mut c = CookieData { text: text.into(), ..Default::default() };
    assert!(m.parse_cookie_text(&mut c, url));
    c
}

#[test]
fn parse_attributes() {
    let c = parsed(
        "id=abc; Path=/x; Domain=foo.com; Max-Age=60; Secure; Version=7; Comment=hi; commenturl=u; \"q=1;2\"",
        None,
    );
    assert_eq!(c.pairs.len(), 9);
    assert_eq!(c.pairs[0], ("id".to_string(), "abc".to_string()));
    assert_eq!(c.pairs[4], ("Secure".to_string(), String::new()));
    assert_eq!(c.pairs[8], ("q".to_string(), "1;2".to_string()));
    assert_eq!(c.path, "/x");
    assert_eq!(c.domain, ".foo.com");
    assert_eq!(c.expires, 1060);
    assert_eq!((c.secure, c.flags), (1, 7));
    assert_eq!((c.comment.as_str(), c.comment_url.as_str()), ("hi", "u"));
    // Domain and path were given: the text is not extended.
    assert!(c.text.starts_with("id=abc;") && !c.text.contains("domain="));
    // A domain that already starts with '.' keeps it; Discard expires at 1.
    let c = parsed("a=1; Domain=.x.org; Discard", None);
    assert_eq!((c.domain.as_str(), c.expires), (".x.org", 1));
}

#[test]
fn parse_defaults_from_url_and_without_one() {
    let c = parsed("a=1", None);
    assert_eq!((c.domain.as_str(), c.path.as_str(), c.expires), ("", "/", 2));
    assert_eq!(c.text, "a=1; path=/");
    let c = parsed("a=1", Some("http://www.foo.com/dir/page"));
    assert_eq!(c.domain, ".foo.com");
    assert_eq!(c.path, "/dir/page");
    assert_eq!(c.text, "a=1;  domain=.foo.com; path=/dir/page");
    // A host with no '.' loses everything: no domain.
    let c = parsed("a=1", Some("http://localhost/p"));
    assert_eq!(c.domain, "");
    assert_eq!(c.text, "a=1; path=/p");
    // Text with no pair at all (a lone quote) gives none.
    assert!(parsed("\"", None).pairs.is_empty());
}

#[test]
fn parse_expires_and_ports() {
    let want = time_string_to_seconds(b"Sun, 06 Nov 1994 08:49:37 GMT").cast_unsigned();
    assert_ne!(want, 0);
    let c = parsed("a=1; Expires=Sun, 06 Nov 1994 08:49:37 GMT", None);
    assert_eq!(c.expires, want);
    // An unparsable date falls back to now + one day.
    assert_eq!(parsed("a=1; Expires=never", None).expires, 1000 + 86400);
    // Port: the last item of the list is dropped (the original's loop stops one early).
    assert_eq!(parsed("a=1; Port=80,81,82", None).ports, vec![80, 81]);
    assert_eq!(parsed("a=1; Port=8080", None).ports, Vec::<u32>::new());
    assert_eq!(parsed("a=1; Port=", None).ports, vec![80]);
    // GetPort does not parse the URL and nothing has parsed it yet: the port is 0 here.
    assert_eq!(parsed("a=1; Port=", Some("http://h.com:8080/")).ports, vec![80]);
    assert_eq!(parsed("a=1; Port=", Some("http://h.com/")).ports, vec![80]);
}

#[test]
fn add_cookie_text_stores_replaces_and_refuses() {
    let m = mgr();
    assert!(!m.add_cookie_text("", None));
    assert!(m.add_cookie_text("a=1; Max-Age=100", None));
    assert!(m.add_cookie_text("b=2; Max-Age=100", None));
    assert_eq!(m.cookies().len(), 2);
    // Same name, domain and path replaces (the new one goes to the end).
    assert!(m.add_cookie_text("a=9; Max-Age=500", None));
    let jar = m.cookies();
    assert_eq!(jar.len(), 2);
    assert_eq!(jar[1].pairs[0].1, "9");
    assert_eq!(jar[1].expires, 1500);
    // An already expired one removes its equivalent and is refused.
    assert!(!m.add_cookie_text("a=0; Max-Age=0", None));
    assert_eq!(m.cookies().len(), 1);
    assert_eq!(m.cookies()[0].pairs[0].0, "b");
    // A session cookie (expiry 2) is accepted.
    assert!(m.add_cookie_text("s=1", None));
    assert_eq!(m.cookies()[1].expires, SESSION_COOKIE_EXPIRES);
}

#[test]
fn add_cookie_without_pairs_parses_its_text() {
    let m = mgr();
    let c = CookieData { text: "x=1; Max-Age=10".into(), ..Default::default() };
    assert!(m.add_cookie(&c, None));
    assert_eq!(m.cookies()[0].pairs[0], ("x".to_string(), "1".to_string()));
    assert!(!m.add_cookie(&CookieData::default(), None));
    // The original recurses forever when the parse yields no pair; here it is refused.
    assert!(!m.add_cookie(&CookieData { text: "\"".into(), ..Default::default() }, None));
    assert_eq!(m.cookies().len(), 1);
}

#[test]
fn add_cookie_checks_the_url() {
    let ok = |text: &str, url: &str| mgr().add_cookie_text(text, Some(url));
    assert!(ok("a=1; Domain=foo.com; Path=/; Max-Age=9", "http://www.foo.com/p"));
    assert!(ok("a=1; Max-Age=9", "http://www.foo.com/p"));
    // The server may have no '.' before the domain; a.b.foo.com has one.
    assert!(!ok("a=1; Domain=foo.com; Max-Age=9", "http://a.b.foo.com/"));
    assert!(!ok("a=1; Domain=bar.com; Max-Age=9", "http://www.foo.com/"));
    // Path must be a prefix of the URL's path.
    assert!(ok("a=1; Path=/dir; Max-Age=9", "http://www.foo.com/dir/x"));
    assert!(!ok("a=1; Path=/zzz; Max-Age=9", "http://www.foo.com/dir/x"));
    // Domain shape: too short, trailing '.', no inner '.'.
    assert!(!ok("a=1; Domain=a; Max-Age=9", "http://a.com/"));
    assert!(!ok("a=1; Domain=foo.com.; Max-Age=9", "http://www.foo.com/"));
    assert!(!ok("a=1; Domain=.com; Max-Age=9", "http://www.com/"));
    assert!(!ok("a=1; Max-Age=9", "http://localhost/"));
    // Ports: [80] accepts the default port, [81,82] does not; a URL port is compared.
    assert!(ok("a=1; Port=80,81; Max-Age=9", "http://www.foo.com/"));
    assert!(!ok("a=1; Port=81,82,83; Max-Age=9", "http://www.foo.com/"));
    assert!(ok("a=1; Port=8080,1; Max-Age=9", "http://www.foo.com:8080/"));
}

#[test]
fn equivalent_index_and_remove_oldest() {
    let m = mgr();
    let mk = |name: &str, domain: &str, path: &str, expires: u32| CookieData {
        text: format!("{name}=1"),
        pairs: vec![(name.to_string(), "1".to_string())],
        domain: domain.into(),
        path: path.into(),
        expires,
        ..Default::default()
    };
    m.push_cookie(mk("a", ".x.com", "/", 5000));
    m.push_cookie(mk("a", ".y.com", "/", 3000));
    m.push_cookie(CookieData { text: "nopairs".into(), expires: 9000, ..Default::default() });
    assert_eq!(m.get_equivalent_cookie_data_index(&mk("a", ".y.com", "/", 1)), 1);
    assert_eq!(m.get_equivalent_cookie_data_index(&mk("a", ".y.com", "/p", 1)), u32::MAX);
    assert_eq!(m.get_equivalent_cookie_data_index(&mk("b", ".x.com", "/", 1)), u32::MAX);
    assert_eq!(m.get_equivalent_cookie_data_index(&CookieData::default()), u32::MAX);
    // RemoveOldestCookies: expired ones go first and their count is the result.
    m.push_cookie(mk("old", ".z.com", "/", 10));
    assert_eq!(m.remove_oldest_cookies(0, None), 1);
    assert_eq!(m.cookies().len(), 3);
    assert_eq!(m.remove_oldest_cookies(1, None), 0);
    assert_eq!(m.remove_oldest_cookies(4, Some(".x.com")), 0);
    assert_eq!(m.remove_oldest_cookies(4, Some("")), 0);
    assert_eq!(m.cookies().len(), 3);
}

#[test]
fn a_full_jar_asks_for_the_oldest_to_go_and_still_stores() {
    let m = mgr();
    m.max_cookies.set(2);
    m.push_cookie(ck("x", 10));
    m.push_cookie(ck("y", 5000));
    assert!(m.add_cookie_text("n=1; Max-Age=50", None));
    // The expired one went (RemoveExpiredCookies), then the new one was pushed.
    let names: Vec<_> = m.cookies().into_iter().map(|c| c.text).collect();
    assert_eq!(names, ["y", "n=1; Max-Age=50; path=/"]);
}

#[test]
fn reading_a_text_data_file_adds_its_cookies() {
    let path = tmp("read");
    std::fs::write(&path, b"[CookieData]\nCookieData00000=a=1; Max-Age=100\nCookieData00001=b=2\n").unwrap();
    let m = mgr();
    *m.path.borrow_mut() = path.clone();
    assert!(m.read_cookie_data_file());
    let jar = m.cookies();
    assert_eq!(jar.len(), 2);
    assert_eq!(jar[0].expires, 1100);
    assert_eq!(jar[1].expires, SESSION_COOKIE_EXPIRES);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn encrypted_data_file_round_trips_through_binary_entries() {
    let path = tmp("binary");
    let _ = std::fs::remove_file(&path);
    let m = mgr();
    *m.path.borrow_mut() = path.clone();
    m.set_should_encrypt_cookie_data_file(true);
    assert!(m.add_cookie_text("k=v; Max-Age=100", None));
    assert!(m.add_cookie_text("s=1", None)); // session: not saved
    assert!(m.write_cookie_data_file());
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.contains("Binary = 1"), "{file}");
    // "k=v; Max-Age=100; path=/" in hex.
    let hex: String = "k=v; Max-Age=100; path=/".bytes().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02X}");
        s
    });
    assert!(file.contains(&format!("CookieData00000 = {hex}")), "{file}");
    assert!(!file.contains("CookieData00001"));
    let m2 = mgr();
    *m2.path.borrow_mut() = path.clone();
    assert!(m2.read_cookie_data_file());
    let jar = m2.cookies();
    assert_eq!(jar.len(), 1);
    assert_eq!(jar[0].pairs[0], ("k".to_string(), "v".to_string()));
    assert_eq!(jar[0].expires, 1100);
    // A corrupt entry (bad hex) stops the read.
    std::fs::write(&path, b"[Admin]\nBinary = 1\n[CookieData]\nCookieData00000 = ZZ\n").unwrap();
    assert!(m2.read_cookie_data_file());
    assert!(m2.cookies().is_empty());
    let _ = std::fs::remove_file(&path);
}
