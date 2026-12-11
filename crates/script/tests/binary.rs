//! Data of the script layer checked against the Mac executable itself.
//! Run with `cargo test -p script --test binary -- --ignored`.

use script::lua::compat::COMPAT_WITH_LUA4_SCRIPT;
use script::ui::legacy_control::RES_INSTANCES;

/// The Mac executable, next to the `GameData` folder (`AVENUE_GAMEDATA`, else the default Steam install).
fn bin() -> std::path::PathBuf {
    framework::install_dir::game_data_dir()
        .and_then(|d| d.parent().map(|contents| contents.join("MacOS/Sim City 4 Deluxe Editionsub")))
        .unwrap_or_default()
}

/// Minimal Mach-O 64 reader: vmaddr -> bytes through the `LC_SEGMENT_64` table.
struct MachO {
    data: Vec<u8>,
    segs: Vec<(u64, u64, u64)>, // vmaddr, fileoff, filesize
}

impl MachO {
    fn open() -> Self {
        let data = std::fs::read(bin()).expect("the Steam SimCity 4 Deluxe executable");
        let u32_at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
        let u64_at = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().unwrap());
        assert_eq!(u32_at(0), 0xfeed_facf);
        let ncmds = u32_at(16) as usize;
        let mut off = 32;
        let mut segs = Vec::new();
        for _ in 0..ncmds {
            let (cmd, size) = (u32_at(off), u32_at(off + 4) as usize);
            if cmd == 0x19 {
                segs.push((u64_at(off + 24), u64_at(off + 40), u64_at(off + 48)));
            }
            off += size;
        }
        Self { data, segs }
    }
    fn at(&self, va: u64) -> &[u8] {
        let &(vm, fo, _) = self.segs.iter().find(|&&(vm, _, fs)| (vm..vm + fs).contains(&va)).expect("mapped");
        &self.data[(fo + va - vm).wrap::<usize>()..]
    }
    fn u64(&self, va: u64) -> u64 {
        u64::from_le_bytes(self.at(va)[..8].try_into().unwrap())
    }
    fn u32(&self, va: u64) -> u32 {
        u32::from_le_bytes(self.at(va)[..4].try_into().unwrap())
    }
    fn cstr(&self, va: u64) -> &[u8] {
        let b = self.at(va);
        &b[..b.iter().position(|&c| c == 0).unwrap()]
    }
    fn has(&self, needle: &[u8]) -> bool {
        self.data.windows(needle.len()).any(|w| w == needle)
    }
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn compat_script_is_the_binary_string() {
    let m = MachO::open();
    // `kLua5CompatWithLua4ScriptString` (__DATA) points into __cstring.
    let p = m.u64(0x1_00b1_5d88);
    assert_eq!(p, 0x1_009f_b3b3);
    let s = m.cstr(p);
    assert_eq!(s.len(), 4071);
    assert_eq!(s, COMPAT_WITH_LUA4_SCRIPT.as_bytes());
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn embedded_lua_is_5_0() {
    let m = MachO::open();
    assert!(m.has(b"\0Lua 5.0\0"));
    assert!(!m.has(b"Lua 5.0.1") && !m.has(b"Lua 5.0.2") && !m.has(b"Lua 5.0.3"));
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn thread_lib_strings() {
    let m = MachO::open();
    // Lua5ThreadLib::Status literals of the original game.
    assert_eq!(m.cstr(0x1_009f_c56a), b"dead");
    assert_eq!(m.cstr(0x1_009f_c56f), b"suspended");
    assert_eq!(m.cstr(0x1_009f_7887), b"running");
    for s in [
        "Lua function is expected as the first parameter.",
        "numeric thread ID",
        "Lua thread %d can only be killed by itlself or its parent.",
        "Bad Lua thread ID: %d",
        "Destruction of the main Lua thread is disallowed.",
        "Lua thread %d is already running.",
        "Lua thread %d is only resumable by its parent.",
        "Resuming Lua thread with invalid ID: %d.",
        "<unknown description>",
        "Main - \"%s\" - %d",
    ] {
        let mut z = vec![0u8];
        z.extend_from_slice(s.as_bytes());
        z.push(0);
        assert!(m.has(&z), "{s}");
    }
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn caption_resolution_instances() {
    let m = MachO::open();
    // InterpretPropertiesWinCommon::resInstances (__TEXT,__const)
    let got: Vec<u32> = (0..4).map(|i| m.u32(0x1_00a2_4030 + 4 * i)).collect();
    assert_eq!(got, RES_INSTANCES);
}

// Legacy vocabulary tables, built by straight-line code.
// Each control-vocabulary builder assembles a string on the stack (short strings stored inline, long ones in a heap buffer, sizes from a constant), passes it with its value to the translation table through a virtual call, and inserts interface and class-ID nodes into the interpret and CLSID-to-IID maps.
// The emulation below replays those stores and captures the string at every indirect call.

use std::collections::HashMap;
use std::process::Command;

use framework::cast::*;
use script::ui::legacy_control::control_classes;
use script::ui::vocabulary_table::LEGACY_VOCABULARY;

#[derive(Clone, Debug, PartialEq)]
enum V {
    Imm(u64),
    Stack(i64),
    Heap(u32, i64),
    Sym(String),
    Xmm([u8; 16]),
}

type Loc = (u32, i64); // (0 = stack, n = heap block n), offset

fn reg64(r: &str) -> String {
    let r = r.trim_start_matches('%');
    let base = match r {
        "eax" | "ax" | "al" => "rax",
        "ebx" | "bx" | "bl" => "rbx",
        "ecx" | "cx" | "cl" => "rcx",
        "edx" | "dx" | "dl" => "rdx",
        "esi" | "si" | "sil" => "rsi",
        "edi" | "di" | "dil" => "rdi",
        "ebp" => "rbp",
        "esp" => "rsp",
        _ => r,
    };
    // r8d / r8w / r8b -> r8
    if base.starts_with('r') && base[1..].trim_end_matches(['d', 'w', 'b']).parse::<u32>().is_ok() {
        return base.trim_end_matches(['d', 'w', 'b']).to_string();
    }
    base.to_string()
}

fn split_ops(a: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0);
    for c in a.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(cur.trim().to_string());
                cur.clear();
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn parse_int(s: &str) -> i64 {
    let (neg, t) = s.strip_prefix('-').map_or((false, s), |t| (true, t));
    let v = match t.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).unwrap().cast_signed(),
        None => t.parse::<i64>().unwrap(),
    };
    if neg { -v } else { v }
}

struct Emu {
    regs: HashMap<String, V>,
    mem: HashMap<Loc, u8>,
    ptrs: HashMap<Loc, V>,
    heaps: u32,
}

impl Emu {
    fn loc(&self, op: &str) -> Option<Loc> {
        let (disp, rest) = op.split_once('(')?;
        let r = reg64(rest.trim_end_matches(')'));
        if r.contains(',') {
            return None;
        }
        let off = if disp.is_empty() { 0 } else { parse_int(disp) };
        if r == "rbp" {
            return Some((0, off));
        }
        match self.regs.get(&r)? {
            V::Stack(o) => Some((0, o + off)),
            V::Heap(h, o) => Some((*h, o + off)),
            _ => None,
        }
    }
    fn store(&mut self, l: Loc, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            self.mem.insert((l.0, l.1 + i.wrap::<i64>()), *b);
        }
    }
    fn load(&self, l: Loc, n: usize) -> Vec<u8> {
        (0..n).map(|i| *self.mem.get(&(l.0, l.1 + i.wrap::<i64>())).unwrap_or(&0)).collect()
    }
}

struct Found {
    calls: Vec<(String, u32)>,
    interp: Vec<(u32, String)>,
    clsmap: Vec<(u32, u32)>,
}

fn symbols() -> Vec<(u64, String)> {
    let out = Command::new("nm").arg("-n").arg(bin()).output().expect("nm").stdout;
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, ' ');
            let a = u64::from_str_radix(p.next()?, 16).ok()?;
            p.next()?;
            Some((a, p.next()?.to_string()))
        })
        .collect()
}

fn replay(m: &MachO, syms: &[(u64, String)], name: &str) -> Found {
    let f = format!("ControlVocabulary{name}");
    let sym = format!("__ZN16cGZLegacyControl{}{}Ev", f.len(), f);
    let i = syms.iter().position(|(_, n)| *n == sym).unwrap_or_else(|| panic!("{sym}"));
    let (start, end) = (syms[i].0, syms[i + 1..].iter().find(|(a, _)| *a > syms[i].0).unwrap().0);
    let out = Command::new("otool").args(["-tV", "-p", &sym]).arg(bin()).output().expect("otool").stdout;
    let text = String::from_utf8_lossy(&out).into_owned();
    let mut ins: Vec<(u64, String, String, String)> = Vec::new();
    for l in text.lines() {
        let Some((a, rest)) = l.split_once('\t') else { continue };
        let Ok(ad) = u64::from_str_radix(a, 16) else { continue };
        if ad < start {
            continue;
        }
        if ad >= end {
            break;
        }
        let (op, args) = rest.split_once('\t').unwrap_or((rest, ""));
        let args = args.split("##").next().unwrap().trim().to_string();
        ins.push((ad, op.trim().to_string(), args, l.to_string()));
    }
    let mut e = Emu { regs: HashMap::new(), mem: HashMap::new(), ptrs: HashMap::new(), heaps: 0 };
    let mut found = Found { calls: Vec::new(), interp: Vec::new(), clsmap: Vec::new() };
    for k in 0..ins.len() {
        let (ad, op, args, raw) = &ins[k];
        let next = ins.get(k + 1).map_or(end, |x| x.0);
        let ops = split_ops(args);
        let sz = |c: char| match c {
            'b' => 1,
            'w' => 2,
            'l' => 4,
            _ => 8,
        };
        if (op == "xorl" || op == "xorq") && ops[0] == ops[1] {
            e.regs.insert(reg64(&ops[0]), V::Imm(0));
        } else if let Some(kind) =
            ["add", "sub", "or", "and", "xor"].iter().find(|k| op.len() == k.len() + 1 && op.starts_with(*k))
        {
            let d = reg64(&ops[1]);
            let bits = if op.ends_with('q') { 64 } else { 32 };
            let src = if let Some(i) = ops[0].strip_prefix('$') {
                Some(V::Imm(parse_int(i).cast_unsigned()))
            } else {
                e.regs.get(&reg64(&ops[0])).cloned()
            };
            let res = match (e.regs.get(&d).cloned(), src) {
                (Some(V::Imm(a)), Some(V::Imm(b))) => {
                    let v = match *kind {
                        "add" => a.wrapping_add(b),
                        "sub" => a.wrapping_sub(b),
                        "or" => a | b,
                        "and" => a & b,
                        _ => a ^ b,
                    };
                    Some(V::Imm(if bits == 32 { v & 0xffff_ffff } else { v }))
                }
                (Some(V::Stack(o)), Some(V::Imm(b))) if *kind == "add" => Some(V::Stack(o + b.cast_signed())),
                (Some(V::Stack(o)), Some(V::Imm(b))) if *kind == "sub" => Some(V::Stack(o - b.cast_signed())),
                (Some(V::Heap(h, o)), Some(V::Imm(b))) if *kind == "add" => Some(V::Heap(h, o + b.cast_signed())),
                _ => None,
            };
            match res {
                Some(v) => e.regs.insert(d, v),
                None => e.regs.remove(&d),
            };
        } else if op == "leaq" {
            let d = reg64(&ops[1]);
            if ops[0].contains("rip") {
                let s = raw.split("## ").nth(1).unwrap_or("").split_whitespace().next().unwrap_or("").to_string();
                e.regs.insert(d, V::Sym(s));
            } else {
                match e.loc(&ops[0]) {
                    Some((0, o)) => e.regs.insert(d, V::Stack(o)),
                    Some((h, o)) => e.regs.insert(d, V::Heap(h, o)),
                    None => e.regs.remove(&d),
                };
            }
        } else if ["movaps", "movups", "movdqa", "movdqu"].contains(&op.as_str()) {
            if ops[1].starts_with("%xmm") {
                let v = ops[0].strip_suffix("(%rip)").map(|d| {
                    let a = (next.cast_signed() + parse_int(d)).cast_unsigned();
                    V::Xmm(m.at(a)[..16].try_into().unwrap())
                });
                match v {
                    Some(v) => e.regs.insert(reg64(&ops[1]), v),
                    None => e.regs.remove(&reg64(&ops[1])),
                };
            } else if let (Some(V::Xmm(b)), Some(l)) = (e.regs.get(&reg64(&ops[0])).cloned(), e.loc(&ops[1])) {
                e.store(l, &b);
            }
        } else if (op.starts_with("mov") && op.len() == 4) || op == "movabsq" {
            let n = sz(op.chars().last().unwrap());
            let (src, dst) = (&ops[0], &ops[1]);
            if let Some(i) = src.strip_prefix('$') {
                let v = parse_int(i).cast_unsigned();
                if dst.starts_with('%') {
                    e.regs.insert(reg64(dst), V::Imm(if n == 4 { v & 0xffff_ffff } else { v }));
                } else if let Some(l) = e.loc(dst) {
                    e.store(l, &v.to_le_bytes()[..n]);
                }
            } else if src.starts_with('%') {
                let v = e.regs.get(&reg64(src)).cloned();
                if dst.starts_with('%') {
                    match v {
                        Some(v) => e.regs.insert(reg64(dst), v),
                        None => e.regs.remove(&reg64(dst)),
                    };
                } else if let (Some(l), Some(v)) = (e.loc(dst), v) {
                    match v {
                        V::Imm(x) => e.store(l, &x.to_le_bytes()[..n]),
                        V::Stack(_) | V::Heap(..) | V::Sym(_) if n == 8 => {
                            e.ptrs.insert(l, v);
                        }
                        _ => {}
                    }
                }
            } else if dst.starts_with('%') {
                e.regs.remove(&reg64(dst));
            }
        } else if op == "callq" {
            if raw.contains("__Znwm") {
                e.heaps += 1;
                e.regs.insert("rax".into(), V::Heap(e.heaps, 0));
            } else if args.starts_with('*') {
                let word = match e.regs.get("rsi") {
                    Some(V::Stack(b)) => {
                        let b = *b;
                        let size = e.load((0, b + 8), 1)[0];
                        if size & 1 == 0 {
                            Some(e.load((0, b + 9), (size >> 1) as usize))
                        } else {
                            let n = u64::from_le_bytes(e.load((0, b + 0x10), 8).try_into().unwrap()).wrap::<usize>();
                            match e.ptrs.get(&(0, b + 0x18)) {
                                Some(V::Heap(h, o)) => Some(e.load((*h, *o), n)),
                                _ => None,
                            }
                        }
                    }
                    _ => None,
                };
                let value = match e.regs.get("rdx") {
                    Some(V::Imm(v)) => (*v).trunc::<u32>(),
                    _ => panic!("{name}: value at {ad:#x}"),
                };
                let word = String::from_utf8(word.unwrap_or_else(|| panic!("{name}: word at {ad:#x}"))).unwrap();
                found.calls.push((word, value));
            } else if raw.contains("__insert_node_at") {
                if let Some(V::Heap(h, _)) = e.regs.get("rcx").cloned() {
                    let u = |o| u32::from_le_bytes(e.load((h, o), 4).try_into().unwrap());
                    if raw.contains("value_typeIjjEE") {
                        found.clsmap.push((u(0x1c), u(0x20)));
                    } else if let Some(V::Sym(s)) = e.ptrs.get(&(h, 0x28)) {
                        found.interp.push((u(0x20), s.clone()));
                    }
                }
            } else {
                for r in ["rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"] {
                    e.regs.remove(r);
                }
            }
        }
    }
    found
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe and otool"]
fn legacy_vocabulary_is_the_binary_one() {
    let m = MachO::open();
    let syms = symbols();
    let order = [
        "GZWinCommon",
        "GZWinFlatRect",
        "GZWinText",
        "GZWinTextEdit",
        "GZWinListBox",
        "GZWinCombo",
        "GZWinBtn",
        "GZWinBMP",
        "GZWinSlider",
        "GZWinScrollbar",
        "GZWinLineInput",
        "GZWinOptGrp",
        "GZWinSpinner",
        "GZWinOutline",
        "GZWinTextTicker",
        "GZWinFileBrowser",
        "GZWinTreeView",
        "GZWinFolders",
        "GZWinGrid",
        "GZWinCustom",
        "SC3WinGen",
    ];
    let mut words = Vec::new();
    let mut clsmap = Vec::new();
    let mut interp = Vec::new();
    for f in order {
        let r = replay(&m, &syms, f);
        words.extend(r.calls.into_iter().map(|(w, v)| (f, w, v)));
        clsmap.extend(r.clsmap);
        interp.extend(r.interp);
    }
    let table: Vec<(&str, String, u32)> = LEGACY_VOCABULARY.iter().map(|&(f, w, v)| (f, w.to_string(), v)).collect();
    assert_eq!(words.len(), 393);
    for (i, (b, t)) in words.iter().zip(&table).enumerate() {
        assert_eq!(b, t, "entry {i}");
    }
    assert_eq!(words, table);
    assert_eq!(clsmap, control_classes().collect::<Vec<_>>());
    // every IID of the CLSID map has its InterpretProperties function
    let iids: Vec<u32> = interp.iter().map(|(i, _)| *i).collect();
    assert_eq!(iids, control_classes().map(|(_, i)| i).collect::<Vec<_>>());
    assert!(interp.iter().all(|(_, f)| f.contains("InterpretProperties")));
}
