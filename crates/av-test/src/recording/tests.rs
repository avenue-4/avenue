use super::*;
use std::collections::BTreeMap;

#[test]
fn sha256_known_vectors() {
    // FIPS 180-4 examples: the digest keys must equal what tools/sc4record.py (hashlib) computes.
    assert_eq!(key::sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(key::sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(
        key::sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

#[test]
fn case_ids() {
    assert_eq!(key::case_id(None, "diff/zoning_dezone.lua"), "diff.zoning_dezone");
    assert_eq!(key::case_id(Some("city.canon"), "gen/city.lua"), "city.canon");
    assert_eq!(key::case_id(Some("a b/c"), "x.lua"), "a_b_c");
}

#[test]
fn libraries_through_use() {
    let src = "use(\"play\")\n-- use(\"nope\")\nlocal x = reuse(\"no\")\n  use('family') -- tail\n";
    assert_eq!(key::used_libraries(src), ["play", "family"]);
}

#[test]
fn toml_round_trip() {
    let mut files = BTreeMap::new();
    files.insert("scenarios/lua/prelude.lua".to_string(), "ab".to_string());
    let top = [("case", "x.y".to_string()), ("args", "a:\"q\" b:1".to_string()), ("timeout", "600".to_string())];
    let (t, f) = lite::parse(&lite::write(&top, &files));
    assert_eq!(t["case"], "x.y");
    assert_eq!(t["args"], "a:\"q\" b:1");
    assert_eq!(t["timeout"], "600");
    assert_eq!(f, files);
}

#[test]
fn a_key_changes_with_each_input() {
    let mut files = BTreeMap::new();
    files.insert("s.lua".to_string(), "1".to_string());
    let a = key::combine("s.lua", "", &files, "d");
    assert_ne!(a, key::combine("s.lua", "x:1", &files, "d"));
    assert_ne!(a, key::combine("s.lua", "", &files, "e"));
    files.insert("s.lua".to_string(), "2".to_string());
    assert_ne!(a, key::combine("s.lua", "", &files, "d"));
}

#[test]
fn normalise_paths() {
    let p = store::Places { out: Some("/tmp/o/run1"), repo: Some("/w/repo") };
    assert_eq!(
        store::normalise("step 9 sc4test.dump -> true \"/tmp/o/run1/dump-001.txt\" | sim=1\n", &p),
        "step 9 sc4test.dump -> true \"<out>/dump-001.txt\" | sim=1\n"
    );
    assert_eq!(store::normalise("note read /w/repo/scenarios/a.lua\n", &p), "note read <repo>/scenarios/a.lua\n");
    assert_eq!(
        store::normalise("value save \"/var/t/av-e2e-ab12_x/Documents/SimCity 4/c.sc4\" x\n", &p),
        "value save \"<user>/Documents/SimCity 4/c.sc4\" x\n"
    );
    assert_eq!(store::normalise("note av-e2e-12 built\n", &p), "note av-e2e-12 built\n");
}

#[test]
fn the_journal_resumes() {
    let e = journal::Entry {
        utc: "2026-11-30T10:00:00Z".into(),
        case: "a".into(),
        key: "k1".into(),
        outcome: "ok".into(),
        secs: 12,
        runs: 2,
        note: String::new(),
    };
    let rows = journal::parse(&journal::line(&e));
    assert_eq!(rows, [e]);
    assert!(journal::done(&rows, "a", "k1"));
    assert!(!journal::done(&rows, "a", "k2"));
    assert!(!journal::done(&rows, "b", "k1"));
}

#[test]
fn the_outside_table_round_trips_sorted() {
    let rows = vec![
        store::Art { path: "b/shot.png".into(), sha256: "22".into(), size: 5 },
        store::Art { path: "a/pcm-q1.wav".into(), sha256: "11".into(), size: 7 },
    ];
    let parsed = store::parse_outside(&store::outside_text(&rows));
    assert_eq!(parsed, [rows[1].clone(), rows[0].clone()]);
    assert!(store::is_outside("shot-a.png") && store::is_outside("pcm-q1.wav") && !store::is_outside("steps.txt"));
    assert!(
        store::is_recorded_text("dump-003.txt")
            && store::is_recorded_text("ui-tree.txt")
            && !store::is_recorded_text("e2e.log")
    );
}
