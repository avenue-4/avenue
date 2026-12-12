//! Builds the three image libraries the image layer decodes and encodes with,
//! from their original sources vendored in `vendor/`, plus the image layer's own C glue
//! over them (`vendor/glue/`, the JPG_* and PNG_* codec functions):
//!
//! - IJG libjpeg 6a ("6a  7-Feb-96"), ijg.org `jpegsrc.v6a.tar.gz`, sha256
//!   0e963fdd29d5049f61f3dc137bdc9437473a0ad505dbcfc8925f0fcad46c5929;
//! - libpng 1.0.5, `libpng-1.0.5.tar.gz`, sha256
//!   b253ab276870c43f9e0e3cb1084f92fd4d11d9d8d250be48504e04336974de63;
//! - zlib 1.1.3, zlib.net `zlib-1.1.3.tar.gz`, sha256
//!   cae5847bc0e1cf113d3f70d037400da3e47c2e2b7b1c96b0b08447a5fbb906f4.
//!
//! Only the library sources are kept (no tools, tests or docs; no jdatasrc.c /
//! jdatadst.c, whose GSTREAM versions are in the glue). They are unmodified
//! except where the integer widths must be pinned or a 1990s platform test misfires:
//!
//! - zlib `zconf.h`: `uLong` is `unsigned int`; `deflate.h`: `block_start` is
//!   `int`; `zutil.h`: `ulg` is `unsigned long long`. The game's files
//!   expect a 32-bit `uLong`/`long` and a 64-bit `ulg` (adler32 and the deflate
//!   state), and these typedefs keep those widths on every target.
//! - libpng `pngconf.h`: `png_uint_32`/`png_int_32` are `unsigned int`/`int`
//!   (32 bits: `png_info.height` sits at offset 4).
//! - zlib `zconf.h`, `zutil.h` and libpng `pngconf.h`: `TARGET_OS_MAC` no
//!   longer selects the classic Mac OS code paths (`MacTypes`' `Byte`, `<fp.h>`).
//! - libjpeg `jconfig.h` is new (IJG ships `jconfig.doc`): ANSI C, and `INT32`
//!   pinned to 64 bits, as LP64's `long` makes it (the IDCT multiplies in
//!   64-bit registers), on LLP64 targets too.
//! - libjpeg `jdhuff.c`, `jdphuff.c`, `jdhuff.h`: 6a accepts DC Huffman
//!   symbols above 15 (6b added the check), and with one the decoder indexes
//!   its 16-entry `extend_test`/`extend_offset` tables up to 255 and shifts by
//!   out-of-range counts. The tables here are extended to 256 entries and
//!   `GET_BITS` masks its shift counts the way x86 does, so files with such
//!   tables decode deterministically to the same pixels on every platform
//!   (checked by mutating Huffman tables against the original game).
//! - libpng `pngerror.c`: `png_chunk_error`/`png_chunk_warning` format into
//!   `char msg[16+64]`, but a chunk name of four invalid bytes takes 16
//!   characters, then ": " and up to 64 bytes of message follow, two past the
//!   end; and the message is copied with a fixed 64-byte `memcpy`, reading past
//!   a shorter literal. The buffer is `18+64` (as libpng 1.0.6 made it) and the
//!   copy stops at the message's end. The text is the same up to its NUL, and
//!   the image layer never shows it. MSVC's stack check caught the overrun as
//!   a crash (`STATUS_STACK_BUFFER_OVERRUN`) on a corrupt chunk name.
//!
//! Configuration, as in the binary: libpng with `PNG_USER_MEM_SUPPORTED` (it
//! calls `png_create_read_struct_2`); 16-bit samples chopped, not rescaled
//! (`PNG_READ_16_TO_8_ACCURATE_SCALE_SUPPORTED` off). `PNG_NO_CONSOLE_IO` and
//! `NO_GETENV` only keep libpng off stderr and libjpeg from reading `JPEGMEM`.
//! `glue/gimex_prefix.h` renames every external symbol of the three libraries
//! (`gimex_` prefix), so they cannot collide with, or be interposed on, another
//! zlib/libpng/libjpeg in the process.
//!
//! The code is integer-only on the paths the image layer uses, so the optimisation level
//! does not change results; `-fwrapv -fno-strict-aliasing -fsigned-char` give
//! this pre-C99 code the semantics its authors assumed.
use std::path::{Path, PathBuf};

fn main() {
    let vendor = Path::new("vendor");
    let (jpeg, png, zlib, glue) =
        (vendor.join("jpeg-6a"), vendor.join("libpng-1.0.5"), vendor.join("zlib-1.1.3"), vendor.join("glue"));
    let jpeg_files = [
        "jcapimin.c",
        "jcapistd.c",
        "jccoefct.c",
        "jccolor.c",
        "jcdctmgr.c",
        "jchuff.c",
        "jcinit.c",
        "jcmainct.c",
        "jcmarker.c",
        "jcmaster.c",
        "jcomapi.c",
        "jcparam.c",
        "jcphuff.c",
        "jcprepct.c",
        "jcsample.c",
        "jdapimin.c",
        "jdapistd.c",
        "jdcoefct.c",
        "jdcolor.c",
        "jddctmgr.c",
        "jdhuff.c",
        "jdinput.c",
        "jdmainct.c",
        "jdmarker.c",
        "jdmaster.c",
        "jdmerge.c",
        "jdphuff.c",
        "jdpostct.c",
        "jdsample.c",
        "jerror.c",
        "jfdctflt.c",
        "jfdctfst.c",
        "jfdctint.c",
        "jidctflt.c",
        "jidctfst.c",
        "jidctint.c",
        "jidctred.c",
        "jmemmgr.c",
        "jmemnobs.c",
        "jquant1.c",
        "jquant2.c",
        "jutils.c",
    ];
    let png_files = [
        "png.c",
        "pngerror.c",
        "pngget.c",
        "pngmem.c",
        "pngread.c",
        "pngrio.c",
        "pngrtran.c",
        "pngrutil.c",
        "pngset.c",
        "pngtrans.c",
        "pngwio.c",
        "pngwrite.c",
        "pngwtran.c",
        "pngwutil.c",
    ];
    let zlib_files = [
        "adler32.c",
        "crc32.c",
        "deflate.c",
        "infblock.c",
        "infcodes.c",
        "inffast.c",
        "inflate.c",
        "inftrees.c",
        "infutil.c",
        "trees.c",
        "zutil.c",
    ];
    let glue_files = ["gimex_jpg.c", "gimex_png.c"];

    let mut b = cc::Build::new();
    b.include(&jpeg)
        .include(&png)
        .include(&zlib)
        .include(&glue)
        .define("PNG_USER_MEM_SUPPORTED", None)
        .define("PNG_NO_CONSOLE_IO", None)
        .define("NO_GETENV", None)
        .opt_level(2)
        .warnings(false);
    // Absolute: cl.exe searches for a forced include next to the source file and in the include
    // directories, not in the working directory.
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by cargo"));
    let prefix = manifest.join(&glue).join("gimex_prefix.h");
    if b.get_compiler().is_like_msvc() {
        b.flag(format!("/FI{}", prefix.display()));
    } else {
        b.flag("-include").flag(prefix.to_str().expect("utf-8 path"));
        for flag in [
            "-std=gnu89",
            "-fwrapv",
            "-fno-strict-aliasing",
            "-fsigned-char",
            "-fvisibility=hidden",
            "-ffp-contract=off",
            "-w",
        ] {
            b.flag_if_supported(flag);
        }
    }
    for f in jpeg_files {
        b.file(jpeg.join(f));
    }
    for f in png_files {
        b.file(png.join(f));
    }
    for f in zlib_files {
        b.file(zlib.join(f));
    }
    for f in glue_files {
        b.file(glue.join(f));
    }
    b.compile("gimex_codecs");
    println!("cargo:rerun-if-changed=vendor");
    println!("cargo:rerun-if-changed=build.rs");
}
