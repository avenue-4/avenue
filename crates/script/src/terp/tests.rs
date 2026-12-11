use super::*;

#[derive(Default)]
struct Rec {
    ev: Vec<String>,
}
impl ScriptTarget for Rec {
    fn script_begin(&mut self, _: &mut ScriptTerp) {
        self.ev.push("begin".into());
    }
    fn script_end(&mut self, _: &mut ScriptTerp, ok: bool) {
        self.ev.push(format!("end {ok}"));
    }
    fn script_literal(&mut self, _: &mut ScriptTerp, t: &str) {
        self.ev.push(format!("lit {t:?}"));
    }
    fn begin_execute_tag(&mut self, _: &mut ScriptTerp, tag: u32) -> bool {
        self.ev.push(format!("tag {tag}"));
        true
    }
    fn apply_property(&mut self, _: &mut ScriptTerp, p: u32, v: Option<&VariantValue>) -> bool {
        self.ev.push(format!("prop {p} {v:?}"));
        true
    }
    fn execute_tag(&mut self, _: &mut ScriptTerp, tag: u32, params: &[Param]) -> bool {
        self.ev.push(format!("exec {tag} {}", params.len()));
        true
    }
}

fn run(src: &str, setup: impl FnOnce(&mut ScriptTerp)) -> (bool, Vec<String>) {
    let mut t = ScriptTerp::new();
    setup(&mut t);
    let mut r = Rec::default();
    let ok = t.execute_script_string(&mut r, src);
    (ok, r.ev)
}

#[test]
fn numbers() {
    assert_eq!(convert_to_uint_ptr(b"0x10"), 16);
    assert_eq!(convert_to_uint_ptr(b"0X1f"), 31);
    assert_eq!(convert_to_uint_ptr(b"123"), 123);
    assert_eq!(convert_to_uint_ptr(b"12ab"), 0x12ab);
    assert_eq!(convert_to_uint_ptr(b"10x"), 10);
    assert_eq!(convert_to_uint_ptr(b"4294967296").trunc::<u32>(), 0);
    assert_eq!(convert_to_uint_ptr(b"99999999999999999999999"), u64::MAX);
}

#[test]
fn tags_params_and_literals() {
    let (ok, ev) = run("hi <tag a=1 b=\"x y\" c=word d> tail", |t| {
        t.add_token_u32("tag", 7);
        t.add_token_u32("A", 100);
        t.add_token_u32("b", 101);
        t.add_token_u32("c", 102);
        t.add_token_u32("d", 103);
    });
    assert!(ok);
    assert_eq!(
        ev,
        vec![
            "begin",
            "lit \"hi \"",
            "tag 7",
            "prop 100 Some(Uint32(1))",
            "prop 101 Some(String(\"x y\"))",
            "prop 102 Some(String(\"word\"))",
            "prop 103 None",
            "exec 7 4",
            "lit \" tail\"",
            "end true"
        ]
    );
}

#[test]
fn unknown_tag_and_parm_are_skipped() {
    let (ok, ev) = run("<nope x=1><t junk=5 a=2>", |t| {
        t.add_token_u32("t", 1);
        t.add_token_u32("a", 2);
    });
    assert!(ok);
    assert_eq!(ev, vec!["begin", "tag 1", "prop 2 Some(Uint32(2))", "exec 1 1", "end true"]);
}

#[test]
fn syntax_error_reports_false() {
    let (ok, ev) = run("<t a==1>", |t| {
        t.add_token_u32("t", 1);
        t.add_token_u32("a", 2);
    });
    assert!(!ok);
    assert_eq!(ev.last().unwrap(), "end false");
    let (ok, _) = run("<\"q\">", |_| {});
    assert!(!ok);
}

#[test]
fn vocab_is_case_insensitive_and_stacked() {
    let mut t = ScriptTerp::new();
    t.add_token_u32("Name", 4);
    assert!(!t.add_token_u32("NAME", 5), "duplicates fail");
    let v = Vocab::new_ref();
    v.borrow_mut().add_translation_u32("name", 4884);
    t.push_vocabulary(v);
    assert_eq!(t.get_uint32(b"name"), Some(4884));
    assert!(t.pop_vocabulary());
    assert!(!t.pop_vocabulary());
    assert_eq!(t.get_uint32(b"nAmE"), Some(4));
    t.add_token("s", VariantValue::String("x".into()));
    assert_eq!(t.get_uint32(b"s"), None, "non-u32 translation is not a number");
    assert_eq!(t.get_uint32(b"x1"), None);
}

fn tokens(t: &mut ScriptTerp) {
    t.add_token_u32("t", 1);
    t.add_token_u32("a", 2);
    t.add_token_u32("b", 3);
    t.add_token_u32("c", 4);
    t.add_token_u32("d", 5);
}

/// An empty script runs the begin/end hooks only; text outside a tag, whitespace included, is one
/// literal, and so is a '>' there (state 1 only ever sees text or '<').
#[test]
fn empty_whitespace_and_stray_gt_are_literals() {
    assert_eq!(run("", |_| {}), (true, vec!["begin".to_owned(), "end true".to_owned()]));
    let (ok, ev) = run(" \t\r\n", |_| {});
    assert!(ok);
    assert_eq!(ev, vec!["begin", "lit \" \\t\\r\\n\"", "end true"]);
    let (ok, ev) = run("> a = b >", |_| {});
    assert!(ok);
    assert_eq!(ev, vec!["begin", "lit \"> a = b >\"", "end true"]);
    let (ok, ev) = run("  <t>", tokens);
    assert!(ok);
    assert_eq!(ev, vec!["begin", "lit \"  \"", "tag 1", "exec 1 0", "end true"]);
}

/// The interpreter works on a NUL-terminated copy: everything after the first NUL is ignored,
/// and a tag cut by the NUL is opened but never executed or given its pending parameter.
#[test]
fn nul_ends_the_script() {
    let (ok, ev) = run("<t>\0<t>", tokens);
    assert!(ok);
    assert_eq!(ev, vec!["begin", "tag 1", "exec 1 0", "end true"]);
    let mut t = ScriptTerp::new();
    tokens(&mut t);
    let mut r = Rec::default();
    assert!(t.execute_script(&mut r, b"<t a=1\0>"));
    assert_eq!(r.ev, vec!["begin", "tag 1", "end true"]);
}

/// Quoted values may be empty and may hold '<', '>' and '='; a backslash is not an escape, so a
/// quote after it ends the string and the rest is a syntax error.
#[test]
fn quoted_strings_have_no_escapes() {
    let (ok, ev) = run("<t a=\"\" b=\"x>y=<z\">", tokens);
    assert!(ok);
    assert_eq!(
        ev,
        vec!["begin", "tag 1", "prop 2 Some(String(\"\"))", "prop 3 Some(String(\"x>y=<z\"))", "exec 1 2", "end true"]
    );
    let mut t = ScriptTerp::new();
    tokens(&mut t);
    let mut r = Rec::default();
    assert!(!t.execute_script_string(&mut r, r#"<t a="a\"x">"#));
    assert!(r.ev.contains(&r#"prop 2 Some(String("a\\"))"#.to_owned()), "{:?}", r.ev);
    assert_eq!(t.unknown_parms, vec!["x"]);
    assert_eq!(r.ev.last().unwrap(), "end false");
}

/// A string left open at the end of the input, or a lone quote, ends the token stream without an
/// error; the pending parameter is never applied.
#[test]
fn unterminated_strings_end_the_script_quietly() {
    for src in ["<t a=\"abc", "<t a=\""] {
        let (ok, ev) = run(src, tokens);
        assert!(ok, "{src:?}");
        assert_eq!(ev, vec!["begin", "tag 1", "end true"], "{src:?}");
    }
}

/// Values: `0x` is hex, a digit word with a hex letter is hex, a leading '-' makes a string, and
/// a decimal past 32 bits keeps its low 32 bits. A numeric tag word needs no vocabulary.
#[test]
fn numeric_words_values_and_tags() {
    let (ok, ev) = run("<t a=0x10 b=12ab c=-5 d=4294967296>", tokens);
    assert!(ok);
    assert_eq!(
        ev,
        vec![
            "begin",
            "tag 1",
            "prop 2 Some(Uint32(16))",
            "prop 3 Some(Uint32(4779))",
            "prop 4 Some(String(\"-5\"))",
            "prop 5 Some(Uint32(0))",
            "exec 1 4",
            "end true"
        ]
    );
    let (ok, ev) = run("<7 100=1 0x65>", |_| {});
    assert!(ok);
    assert_eq!(ev, vec!["begin", "tag 7", "prop 100 Some(Uint32(1))", "prop 101 None", "exec 7 2", "end true"]);
}

/// A vocabulary word holding a non-u32 variant is a valid value (the variant itself) but not a
/// tag or parameter name, which is then skipped as unknown.
#[test]
fn non_numeric_vocabulary_words() {
    let setup = |t: &mut ScriptTerp| {
        tokens(t);
        t.add_token("greet", VariantValue::String("hello".into()));
    };
    let (ok, ev) = run("<t a=greet><greet a=1><t greet=1 b>", setup);
    assert!(ok);
    assert_eq!(
        ev,
        vec![
            "begin",
            "tag 1",
            "prop 2 Some(String(\"hello\"))",
            "exec 1 1",
            "tag 1",
            "prop 3 None",
            "exec 1 1",
            "end true"
        ]
    );
}

/// After an unknown parameter name, `=value` is skipped; chains of unknown names are skipped
/// too, but `=` followed by '>' is a syntax error.
#[test]
fn unknown_parameters_skip_their_values() {
    let mut t = ScriptTerp::new();
    tokens(&mut t);
    let mut r = Rec::default();
    assert!(t.execute_script_string(&mut r, "<t junk=\"x y\" j1 j2 a j3=4>"));
    assert_eq!(r.ev, vec!["begin", "tag 1", "prop 2 None", "exec 1 1", "end true"]);
    assert_eq!(t.unknown_parms, vec!["junk", "j1", "j2", "j3"]);
    let (ok, ev) = run("<t junk=>", tokens);
    assert!(!ok);
    assert_eq!(ev, vec!["begin", "tag 1", "end false"]);
}

/// `<>` and `<   >` are empty tags; an unknown tag skips everything up to its '>' (including
/// quotes and '=').
#[test]
fn empty_and_unknown_tags() {
    let (ok, ev) = run("<><   >< nope = \"=\" x=y ><t>", tokens);
    assert!(ok);
    assert_eq!(ev, vec!["begin", "tag 1", "exec 1 0", "end true"]);
}

/// Repeated parameters are all applied and all passed to the tag, in order.
#[test]
fn repeated_parameters_are_kept_in_order() {
    let (ok, ev) = run("<t a=1 a=2 a>", tokens);
    assert!(ok);
    assert_eq!(
        ev,
        vec![
            "begin",
            "tag 1",
            "prop 2 Some(Uint32(1))",
            "prop 2 Some(Uint32(2))",
            "prop 2 None",
            "exec 1 3",
            "end true"
        ]
    );
}

/// The same interpreter runs again after a failed run and after a run cut inside an open tag:
/// the state machine and the open tag are reset, and the parameter list starts empty.
#[test]
fn state_resets_between_runs() {
    let mut t = ScriptTerp::new();
    tokens(&mut t);
    let mut r = Rec::default();
    assert!(!t.execute_script_string(&mut r, "<t =>"));
    assert!(t.execute_script_string(&mut r, "<t"));
    let mut r = Rec::default();
    assert!(t.execute_script_string(&mut r, "<t>"));
    assert_eq!(r.ev, vec!["begin", "tag 1", "exec 1 0", "end true"]);
}

/// A target that starts another script from inside a running one is refused (the interpreter is
/// not re-entrant) and the outer script is not disturbed.
#[test]
fn reentrant_execution_is_refused() {
    #[derive(Default)]
    struct Nested {
        inner: Vec<bool>,
        tags: Vec<u32>,
    }
    impl ScriptTarget for Nested {
        fn script_begin(&mut self, terp: &mut ScriptTerp) {
            let mut other = Rec::default();
            self.inner.push(terp.execute_script_string(&mut other, "<t>"));
            assert!(other.ev.is_empty(), "the nested run never started");
        }
        fn execute_tag(&mut self, terp: &mut ScriptTerp, tag: u32, _params: &[Param]) -> bool {
            self.tags.push(tag);
            let mut other = Rec::default();
            self.inner.push(terp.execute_script_string(&mut other, "<t>"));
            true
        }
    }
    let mut t = ScriptTerp::new();
    tokens(&mut t);
    let mut n = Nested::default();
    assert!(t.execute_script_string(&mut n, "<t><t a=1>"));
    assert_eq!(n.inner, vec![false, false, false]);
    assert_eq!(n.tags, vec![1, 1]);
}

/// Thousands of parameters and a megabyte of literal text are handled in one pass.
#[test]
fn huge_parameter_lists_and_literals() {
    #[derive(Default)]
    struct Count {
        params: Vec<Param>,
        literal: usize,
    }
    impl ScriptTarget for Count {
        fn script_literal(&mut self, _: &mut ScriptTerp, text: &str) {
            self.literal += text.len();
        }
        fn execute_tag(&mut self, _: &mut ScriptTerp, _: u32, params: &[Param]) -> bool {
            self.params = params.to_vec();
            true
        }
    }
    let mut src = String::from("<t");
    for i in 0..5000u32 {
        src.push_str(&format!(" {}={}", 1000 + i, i));
    }
    src.push('>');
    src.push_str(&"x".repeat(1 << 20));
    let mut t = ScriptTerp::new();
    tokens(&mut t);
    let mut c = Count::default();
    assert!(t.execute_script_string(&mut c, &src));
    assert_eq!(c.params.len(), 5000);
    assert_eq!(c.params[0], (1000, Some(VariantValue::Uint32(0))));
    assert_eq!(c.params[4999], (5999, Some(VariantValue::Uint32(4999))));
    assert_eq!(c.literal, 1 << 20);
}

/// Missing and empty files run nothing (the hooks are not called); a file runs like a string.
#[test]
fn script_files() {
    let dir = std::env::temp_dir();
    let missing = dir.join(format!("terp_missing_{}", std::process::id()));
    let empty = dir.join(format!("terp_empty_{}", std::process::id()));
    let full = dir.join(format!("terp_full_{}", std::process::id()));
    std::fs::write(&empty, b"").unwrap();
    std::fs::write(&full, b"<t a=1>").unwrap();
    let mut t = ScriptTerp::new();
    tokens(&mut t);
    let mut r = Rec::default();
    assert!(!t.execute_script_file(&mut r, missing.to_str().unwrap()));
    assert!(!t.execute_script_file(&mut r, empty.to_str().unwrap()));
    assert!(r.ev.is_empty());
    assert!(t.execute_script_file(&mut r, full.to_str().unwrap()));
    assert_eq!(r.ev, vec!["begin", "tag 1", "prop 2 Some(Uint32(1))", "exec 1 1", "end true"]);
    let _ = std::fs::remove_file(&empty);
    let _ = std::fs::remove_file(&full);
}

/// Vocabulary edits act on the top vocabulary only; the base vocabulary is never popped; the
/// context variant is stored as given; an empty word is not a number.
#[test]
fn vocabulary_stack_edits_and_context() {
    let mut v = Vocab::new();
    assert!(v.is_empty());
    assert!(v.add_translation_u32("w", 1));
    assert!(!v.remove_translation("missing"));
    assert_eq!(v.len(), 1);
    v.clear();
    assert!(v.is_empty());

    let mut t = ScriptTerp::default();
    assert_eq!(t.vocabulary_depth(), 1);
    t.add_token_u32("base", 1);
    let top = Vocab::new_ref();
    t.push_vocabulary(top.clone());
    t.add_token_u32("upper", 2);
    assert_eq!(top.borrow().len(), 1);
    assert!(!t.remove_token("base"), "not in the top vocabulary");
    assert_eq!(t.get_uint32(b"base"), Some(1));
    t.remove_all_tokens();
    assert!(top.borrow().is_empty());
    assert_eq!(t.get_uint32(b"base"), Some(1));
    assert!(t.pop_vocabulary());
    assert!(!t.pop_vocabulary());
    t.remove_all_tokens();
    assert_eq!(t.get_uint32(b"base"), None);
    assert_eq!(t.get_uint32(b""), None);
    assert_eq!(t.get_local_translation(""), None);
    assert!(t.context().is_none());
    t.set_context(Some(VariantValue::Uint32(9)));
    assert_eq!(t.context(), Some(&VariantValue::Uint32(9)));
    t.set_context(None);
    assert!(t.context().is_none());
}
