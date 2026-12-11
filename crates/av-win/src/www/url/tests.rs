use super::*;

fn s(v: Vec<u8>) -> String {
    String::from_utf8(v).unwrap()
}

#[test]
fn http_url_all_components() {
    let u = URL::from_str("HTTP://Example.com:8080/a/b;p=1?x=2#frag");
    assert_eq!(u.get_url_type(), URL_TYPE_HTTP);
    assert_eq!(s(u.get_scheme()), "http");
    assert_eq!(s(u.get_server()), "Example.com");
    assert_eq!(u.get_port(), 8080);
    assert_eq!(s(u.get_absolute_path()), "/a/b");
    assert_eq!(s(u.get_parameters()), ";p=1");
    assert_eq!(s(u.get_query()), "?x=2");
    assert_eq!(s(u.get_fragment()), "#frag");
    assert!(u.is_parsed());
    assert_eq!(s(u.get_full_url()), "HTTP://Example.com:8080/a/b;p=1?x=2#frag");
}

#[test]
fn userinfo_keeps_the_double_slash_like_the_original() {
    // ParseUsernameAndPassword searches '@' from the start, so the username is "//user";
    // the "//" is gone from the working string and ParseServerAndPort finds no server.
    let u = URL::from_str("http://user:pw@host/p");
    assert_eq!(u.get_url_type(), URL_TYPE_HTTP);
    assert_eq!(s(u.get_username()), "//user");
    assert_eq!(s(u.get_password()), "pw");
    assert_eq!(s(u.get_server()), "");
    assert_eq!(s(u.get_absolute_path()), "host/p");
}

#[test]
fn https_is_type_http_and_empty_path_is_slash() {
    let u = URL::from_str("https://host");
    assert_eq!(u.get_url_type(), URL_TYPE_HTTP);
    assert_eq!(s(u.get_server()), "host");
    assert_eq!(s(u.get_absolute_path()), "/");
    assert_eq!(u.get_port(), 0);
}

#[test]
fn server_split_by_semicolon_query_or_fragment() {
    let u = URL::from_str("http://h?q=1");
    assert_eq!(s(u.get_server()), "h");
    assert_eq!(s(u.get_query()), "?q=1");
    assert_eq!(s(u.get_absolute_path()), "");
    let u = URL::from_str("http://h;x#f");
    assert_eq!(s(u.get_server()), "h");
    assert_eq!(s(u.get_fragment()), "#f");
}

#[test]
fn file_url_keeps_the_path_and_drops_localhost() {
    let u = URL::from_str("file:///C:/dir/a%20b.htm");
    assert_eq!(u.get_url_type(), URL_TYPE_FILE);
    assert_eq!(s(u.get_server()), "");
    assert_eq!(s(u.get_absolute_path()), "/C:/dir/a%20b.htm");
    let mut v = b"localhost".to_vec();
    let u2 = URL::new();
    u2.set_parts(URLParts { server: v.clone(), url_type: URL_TYPE_FILE, ..Default::default() });
    v.clear();
    let mut rest = b"/x".to_vec();
    assert!(u2.parse_url_file(&mut rest));
    assert_eq!(s(u2.get_server()), "");
    assert!(rest.is_empty());
}

#[test]
fn ftp_params_and_empty_path_quirk() {
    let u = URL::from_str("ftp://anon@h/pub;type=a");
    assert_eq!(u.get_url_type(), URL_TYPE_FTP);
    let u = URL::from_str("ftp://h");
    assert_eq!(u.get_url_type(), URL_TYPE_FTP);
    assert_eq!(s(u.get_server()), "h");
    assert_eq!(s(u.get_absolute_path()), "");
    let p = URL::new();
    let mut t = b"/d;type=i".to_vec();
    p.parse_url_ftp(&mut t);
    assert_eq!(s(p.parts().path), "/d");
    assert_eq!(s(p.parts().params), ";type=i");
}

#[test]
fn mailto_leaves_the_type_unset_so_the_parse_fails() {
    let u = URL::from_str("mailto:a@b.c");
    assert_eq!(u.get_url_type(), URL_TYPE_NONE);
    assert!(!u.is_parsed());
    assert_eq!(s(u.get_scheme()), "mailto");
}

#[test]
fn news_and_nntp_and_irc() {
    let u = URL::from_str("news://srv/group");
    assert_eq!(u.get_url_type(), URL_TYPE_NNTP);
    assert!(u.is_parsed());
    let u = URL::from_str("irc://irc.example.net:6667/chan");
    assert_eq!(u.get_url_type(), URL_TYPE_IRC);
    assert_eq!(u.get_port(), 6667);
    assert_eq!(s(u.get_server()), "irc.example.net");
}

#[test]
fn url_prefix_is_stripped_in_both_cases() {
    for t in ["URL:http://h/a", "url:http://h/a"] {
        let u = URL::from_str(t);
        assert_eq!(u.get_url_type(), URL_TYPE_HTTP);
        assert_eq!(s(u.get_absolute_path()), "/a");
    }
}

#[test]
fn scheme_less_strings() {
    // f0 set (string constructor): type 9 unless "xyz:" looks like a scheme.
    let u = URL::from_str("sc4://html/foo");
    assert_eq!(u.get_url_type(), URL_TYPE_UNKNOWN);
    assert_eq!(s(u.get_scheme()), "sc4");
    assert_eq!(s(u.get_server()), "html");
    assert_eq!(s(u.get_absolute_path()), "/foo");
    let u = URL::from_str("foo:bar");
    assert_eq!(u.get_url_type(), URL_TYPE_OTHER);
    assert_eq!(s(u.get_scheme()), "foo");
    assert_eq!(s(u.get_absolute_path()), "bar");
    let u = URL::from_str("page.htm");
    assert_eq!(u.get_url_type(), URL_TYPE_UNKNOWN);
    assert_eq!(s(u.get_absolute_path()), "page.htm");
    let u = URL::from_str("a b:c");
    assert_eq!(u.get_url_type(), URL_TYPE_UNKNOWN);
    // f0 clear (default constructor + SetFullURL): the www. guess.
    let u = URL::new();
    u.set_full_url(b"www.site.org/x", true);
    assert_eq!(u.get_url_type(), URL_TYPE_HTTP);
    assert_eq!(s(u.get_server()), "www.site.org");
    let u = URL::new();
    u.set_full_url(b"ftp.site.org/x", true);
    assert_eq!(u.get_url_type(), URL_TYPE_FTP);
    let u = URL::new();
    u.set_full_url(b"plain", true);
    assert_eq!(u.get_url_type(), URL_TYPE_NONE);
}

#[test]
fn set_full_url_resets_the_parse() {
    let u = URL::from_str("http://a/b");
    assert_eq!(s(u.get_server()), "a");
    u.set_full_url(b"http://c/d", false);
    assert_eq!(s(u.get_server()), "a");
    u.set_full_url(b"http://c/d", true);
    assert!(!u.is_parsed());
    assert_eq!(s(u.get_server()), "c");
}

#[test]
fn assign_copies_everything() {
    let a = URL::from_str("http://h:81/p?q");
    a.get_url_type();
    let mut b = URL::new();
    b.assign(&a);
    assert!(b.from_string && b.is_parsed());
    assert_eq!(b.get_port(), 81);
    assert_eq!(s(b.get_query()), "?q");
}

#[test]
fn percent_decoding() {
    let d = |t: &str| s(URL::convert_path_from_encoded_form(t.as_bytes()));
    assert_eq!(d("a%20b"), "a b");
    assert_eq!(d("%41%42"), "AB");
    assert_eq!(d("%zz"), " ");
    assert_eq!(d("100%"), "100%");
    assert_eq!(d("%4"), "%4");
    assert_eq!(s(URL::convert_path_from_url_to_local_form(b"x%2Fy")), "x/y");
}

#[test]
fn change_url_cases() {
    let mut u = URL::from_str("http://old/");
    u.get_url_type();
    assert!(u.change_url(b"http://new/x", None));
    // No base: ParseURL runs on a copy of the string.
    assert!(u.is_parsed());
    assert_eq!(s(u.get_full_url()), "http://new/x");
    let base = URL::from_str("http://b/dir/");
    u.change_url(b"", Some(&base));
    assert_eq!(s(u.get_full_url()), "http://b/dir/");
    u.change_url(b"ftp://f/z", Some(&base));
    assert_eq!(s(u.get_full_url()), "ftp://f/z");
    let empty = URL::new();
    u.change_url(b"rel/page.htm", Some(&empty));
    assert_eq!(s(u.get_full_url()), "rel/page.htm");
}

fn canon(s: &str) -> String {
    let mut v = s.as_bytes().to_vec();
    assert!(URL::canonicalize_path(&mut v));
    String::from_utf8(v).unwrap()
}

#[test]
fn canonicalize_path_cases() {
    assert_eq!(canon(""), "");
    assert_eq!(canon("/a/b"), "/a/b");
    assert_eq!(canon("/a/./b"), "/a/b");
    assert_eq!(canon("./a"), "a");
    assert_eq!(canon("/a/b/../c"), "/a/c");
    assert_eq!(canon("/a/b/c/../../d"), "/a/d");
    assert_eq!(canon("/../a"), "/a");
    assert_eq!(canon("a/../b"), "b");
    assert_eq!(canon("/a/b/.."), "/a/");
    assert_eq!(canon("/a/b/."), "/a/b/");
    assert_eq!(canon("."), "");
    assert_eq!(canon("/a/.hidden/b"), "/a/.hidden/b");
    // "../" is skipped by the "./" pass (the '.' before it) and left in place.
    assert_eq!(canon("../a"), "../a");
    assert_eq!(canon("a/b.."), "a/b..");
}

#[test]
fn make_url_string_from_components_cases() {
    let u = URL::from_str("http://h:81/p;x?q#f");
    u.get_url_type();
    u.make_url_string_from_components();
    assert_eq!(s(u.get_full_url()), "http://h:81/p;x?q#f");
    let mut p = u.parts();
    p.username = b"bob".to_vec();
    p.password = b"pw".to_vec();
    u.set_parts(p);
    u.make_url_string_from_components();
    // The original appends the username again where the password belongs.
    assert_eq!(s(u.get_full_url()), "http://bob:bob@h:81/p;x?q#f");
    let mut p = u.parts();
    p.password.clear();
    p.port = 0;
    u.set_parts(p);
    u.make_url_string_from_components();
    assert_eq!(s(u.get_full_url()), "http://bob@h/p;x?q#f");
}

#[test]
fn change_url_relative_merges_with_the_base() {
    let base = URL::from_str("http://b.com:81/dir/sub/page.htm?bq#bf");
    let mut u = URL::new();
    assert!(u.change_url(b"x/y.htm", Some(&base)));
    assert_eq!(s(u.get_full_url()), "http://b.com:81/dir/sub/x/y.htm");
    assert!(u.change_url(b"../up.htm", Some(&base)));
    assert_eq!(s(u.get_full_url()), "http://b.com:81/dir/up.htm");
    assert!(u.change_url(b"/root.htm", Some(&base)));
    assert_eq!(s(u.get_full_url()), "http://b.com:81/root.htm");
    // Empty path: parameters, query and fragment come from the base while the string's are
    // empty (each only when the one before it was).
    assert!(u.change_url(b"#other", Some(&base)));
    assert_eq!(s(u.get_full_url()), "http://b.com:81/dir/sub/page.htm?bq#other");
    assert!(u.change_url(b"?z=1", Some(&base)));
    assert_eq!(s(u.get_full_url()), "http://b.com:81/dir/sub/page.htm?z=1");
    // The result keeps the merged components.
    assert_eq!(s(u.get_server()), "b.com");
    assert_eq!(u.get_port(), 81);
}

#[test]
fn long_port_digits_are_capped_at_fifteen() {
    let u = URL::from_str("http://h:1234567890123456789/");
    u.get_url_type();
    assert_eq!(u.get_port(), 123456789012345i64.trunc::<i32>());
}
