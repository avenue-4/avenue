//! Builds the vendored Lua 5.0 tree (the original April 2003
//! release, lua.org `lua-5.0.tar.gz`, sha256
//! 4a23b3bcb812538c653033cd39fe9c9bd8030286b945c56eff280d452e4e244e; only the
//! top-level empty `bin/`, `lib/` and the dangling `etc/.exrc` link dropped).
//!
//! It is 5.0, not 5.0.x: the original game carries `"Lua 5.0"` (`lua_version` /
//! `_VERSION`), `newfile` allocates a bare `FILE*` (8 bytes, 5.0.3 has a
//! 16-byte `FileHandle`), `luaB_tostring` has a 64-byte buffer (`subq $0x48`),
//! and there are no `resume_error` / `removevalues` / `tofileh` functions; the
//! whole library recompiled from these sources with clang-902.0.39.2
//! `-O3 -fno-inline` matches the binary function by function (615/615).
//!
//! One deliberate change (B0284, commented in `lvm.c` at `retentry`): the 5.0.1
//! fix that re-points `ci->u.l.pc` at the running `luaV_execute`'s `pc` on every
//! re-entry. Plain 5.0 left it on a dead C frame after a hook-yield, which only
//! worked while the coroutine was resumed from the same stack depth; the game's
//! script server resumes from modal loops too. Same-depth behaviour is unchanged.
//!
//! Number parsing and printing go through `src/locale_shim.c` (hooked by `LUA_USER_H`, the vendored sources are
//! untouched), so a process C locale with a decimal comma cannot break scripts.
//!
//! Configuration matches the original game's Lua build:
//! - `-O3 -fno-inline` (the game's Lua objects were built that way);
//! - `LUA_USERSTATE` = 16 bytes, so `mallocstate` allocates
//!   `sizeof(lua_State) + 16` and returns `block + 16` (the binary does
//!   `luaM_realloc(.., 0xb0)` and `lea 0x10(%rax)`); the engine keeps its
//!   per-state owner pointer at `((void**)L)[-1]`;
//! - only the libraries present in the binary: lauxlib, lbaselib, ldblib,
//!   liolib, lmathlib, lstrlib, ltablib (no loadlib, no lua.c/luac).
use std::path::Path;

fn main() {
    let root = Path::new("lua-5.0");
    let core = [
        "lapi.c",
        "lcode.c",
        "ldebug.c",
        "ldo.c",
        "ldump.c",
        "lfunc.c",
        "lgc.c",
        "llex.c",
        "lmem.c",
        "lobject.c",
        "lopcodes.c",
        "lparser.c",
        "lstate.c",
        "lstring.c",
        "ltable.c",
        "ltm.c",
        "lundump.c",
        "lvm.c",
        "lzio.c",
    ];
    let libs = ["lauxlib.c", "lbaselib.c", "ldblib.c", "liolib.c", "lmathlib.c", "lstrlib.c", "ltablib.c"];
    let mut b = cc::Build::new();
    b.include(root.join("include"))
        .include(root.join("src"))
        .include("src")
        .define("LUA_USER_H", Some("\"locale_shim.h\""))
        .define("LUA_USERSTATE", Some("struct { void *gz_reserved; void *gz_owner; }"))
        .opt_level(3)
        .flag_if_supported("-fno-inline")
        // x86-64 SSE2 never fuses a*b+c; keep other targets from doing it.
        .flag_if_supported("-ffp-contract=off")
        .flag_if_supported("-w")
        .warnings(false);
    // liolib uses tmpnam/popen only when asked; keep the stock defaults.
    for f in core {
        b.file(root.join("src").join(f));
    }
    for f in libs {
        b.file(root.join("src/lib").join(f));
    }
    b.file("src/shim.c");
    b.file("src/locale_shim.c");
    b.compile("lua50");
    println!("cargo:rerun-if-changed=lua-5.0");
    println!("cargo:rerun-if-changed=src/shim.c");
    println!("cargo:rerun-if-changed=src/locale_shim.c");
    println!("cargo:rerun-if-changed=src/locale_shim.h");
    println!("cargo:rerun-if-changed=build.rs");
}
