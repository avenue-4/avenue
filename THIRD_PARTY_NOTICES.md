# Third-party notices

Avenue is licensed GPL-3.0-or-later. The parts below come from other projects.

## NAM DLL (nam-dll)

- Source: https://github.com/NAMTeam/nam-dll
- Copyright (c) 2023-2026 NAM Team contributors
- Licence: LGPL-3.0-or-later (https://www.gnu.org/licenses/lgpl-3.0.html)

Three things in the engine follow the NAM DLL:

- two community fixes, off unless the Community Fixes mod turns them on: commuters no longer loop between
  neighbouring cities through a map corner (`b0401_no_commute_loop`, in `crates/av-sim/src/path_finder.rs`), and
  trains no longer change level where tracks cross at different heights (`b0409_rail_level_jumping`, in
  `crates/av-sim/src/path_finder.rs` and `crates/av-sim/src/traffic_simulator.rs`);
- the dirt road's colour on the transport map (`crates/av-networks/src/network_layout_view.rs`), which shows only
  when the city has dirt roads.

The sources name the NAM DLL feature at each of those places. LGPL-3.0-or-later code may be combined into a
GPL-3.0-or-later work. Avenue includes neither the NAM DLL itself nor the Network Addon Mod's data.

## Resource Loading Hooks DLL (sc4-resource-loading-hooks)

- Source: https://github.com/0xC0000054/sc4-resource-loading-hooks (version 2.0.1)
- Copyright (C) 2024, 2025 Nicholas Hayes
- Licence: LGPL-3.0-or-later (https://www.gnu.org/licenses/lgpl-3.0.html)
- Its Exemplar Patching is based on submenus-dll (https://github.com/memo33/submenus-dll), LGPL-3.0.

`crates/av-res/src/exemplar_patches.rs` follows the DLL's Exemplar Patching code (cohorts in group 0xb03697d1 whose
property 0x0062e78a names the exemplars they patch) and carries a header naming the files it is ported from. It runs
only when a mod publishes the `exemplar_patching` rule or opts in, and never in a deterministic run.

## Community fixes based on SimCity 4 community projects

Some community fixes in the engine are based on these SimCity 4 community DLL plugins. They are written in Rust;
Avenue ships no DLL. Each one stays off unless the Community Fixes mod
([avenue-4/community-fixes](https://github.com/avenue-4/community-fixes)) turns it on, and that mod's README lists
the projects too.

| Project | Author | Licence | Fix | Engine sites |
|---|---|---|---|---|
| [nam-dll](https://github.com/NAMTeam/nam-dll) | NAM Team | LGPL-3.0 | B0593 (rail tunnels with the level fix; see also the NAM DLL section above) | `crates/av-sim/src/traffic_simulator.rs` |
| [sc4-lua-extensions](https://github.com/0xC0000054/sc4-lua-extensions) | Null 45 (Nicholas Hayes) | LGPL-3.0 | B0421 (script errors logged again) | `crates/av-lua/src/lua.rs` |
| [sc4-dbpf-loading](https://github.com/0xC0000054/sc4-dbpf-loading) | Null 45 (Nicholas Hayes) | LGPL-2.1-or-later | B0420 (only plugin files are opened) | `crates/persist/src/resource.rs`, `crates/avenue/src/app/reg.rs` |
| [sc4-lot-network-scoring-test](https://github.com/0xC0000054/sc4-lot-network-scoring-test) | Null 45 (Nicholas Hayes) | LGPL-3.0 | B0406 (commercial lot network scores) | `crates/av-sim/src/tract_developer.rs` |
| [sc4-remove-phantom-budget-items](https://github.com/0xC0000054/sc4-remove-phantom-budget-items) | Null 45 (Nicholas Hayes) | MIT, Copyright (c) 2024 Nicholas Hayes | B0411 (phantom budget lines) | `crates/av-sim/src/department_budget.rs` |
| [submenus-dll](https://github.com/memo33/submenus-dll) | memo33 | LGPL-3.0 | B0579 (missing menu icons) | `crates/av-view/src/view3_d_win.rs` |
| [sc4-thumbnail-fix-dll](https://github.com/memo33/sc4-thumbnail-fix-dll) | memo33 | LGPL-3.0 | B0407 (region thumbnail rows) | `crates/av-lib/src/utility.rs` |
| [transparent-texture-fix-dll](https://github.com/memo33/transparent-texture-fix-dll) | memo33 | LGPL-3.0 | B0581 (holes after the underground view) | `crates/av-lib/src/lot_base_texture_occupant.rs` |
| [SC4-System-Integration-Module](https://github.com/CAMTeam/SC4-System-Integration-Module) | CAM Team | LGPL-2.1 | B0402 (port upgrades), B0410 (funding drift), B0414 (job capacity per wealth) | `crates/av-sim/src/port_developer.rs`, `crates/av-sim/src/department_budget.rs`, `crates/av-sim/src/lot.rs` |
| [sc4-seaport-demand-cap-fix](https://github.com/CAMTeam/SC4-System-Integration-Module/blob/staging/src/fixes/LICENSE-sc4-seaport-demand-cap-fix.txt) | Null 45 (Nicholas Hayes) | LGPL-2.1 | B0430 (seaport trip factors) | `crates/av-sim/src/demand_simulator.rs` |
| [nam-dll](https://github.com/NAMTeam/nam-dll), `Rul2Engine.cpp` | NAM Team | LGPL-3.0 | B0415 (the tile conflict rules looked up through a hash index) | `crates/av-networks/src/network_tool.rs` |
| [SC4Fix](https://github.com/nsgomez/sc4fix), `PuzzlePieceTE.cpp` | Nelson Gomez (simmaster07) | MIT, Copyright (c) 2015 Nelson Gomez (simmaster07) | B0403 (no crash with a puzzle piece over a transit-enabled lot) | `crates/av-networks/src/network_tool.rs` |
| [sc4-lua-sandbox-dll](https://github.com/memo33/sc4-lua-sandbox-dll) | memo33 | LGPL-3.0 | B0432 (Lua scripts cannot reach files or the system) | `crates/av-lua/src/lua.rs`, `crates/avenue/src/app/init.rs` |

LGPL-2.1, LGPL-2.1-or-later and LGPL-3.0 code may be combined into a GPL-3.0-or-later work. The licence of the two MIT
projects:

```text
Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of
the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS
OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## FidelityFX CAS (contrast adaptive sharpening)

- Source: https://github.com/GPUOpen-Effects/FidelityFX-CAS
- Copyright (c) 2020 Advanced Micro Devices, Inc. All rights reserved.
- Licence: MIT (the same text as above)

The sharpening in the composite pass (`crates/graphic/src/wgpu_driver/compositor.rs`, turned on by the Visual
Clarity mod) is based on AMD's CAS filter: the weight `-amp / mix(8, 5, sharpness)`, with `amp` from the local
minimum and maximum of the cross of four neighbours.

## Lua 5.0

- Source: https://www.lua.org (`lua-5.0.tar.gz`, the April 2003 release), vendored in `crates/lua50-sys/lua-5.0/`
- Copyright (C) 2003 Tecgraf, PUC-Rio
- Licence: MIT (`crates/lua50-sys/lua-5.0/COPYRIGHT`, reproduced below)

Avenue compiles the core and the auxiliary, base, debug, I/O, math, string and table libraries (no `loadlib`, `lua.c`
or `luac`). Changes to the original tree: the top-level empty `bin/` and `lib/` folders and the dangling `etc/.exrc`
link are dropped, and `src/lvm.c` carries the Lua 5.0.1 fix that re-points the saved `pc` on every re-entry of
`luaV_execute` (commented at `retentry`). Number parsing and printing go through
`crates/lua50-sys/src/locale_shim.c`, outside the vendored tree.

```text
Copyright (C) 2003 Tecgraf, PUC-Rio.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.  IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## Figtree font

- Source: https://github.com/erikdkennedy/figtree
- Copyright 2022 The Figtree Project Authors
- Licence: SIL Open Font License 1.1 (https://openfontlicense.org); the full text sits next to each copy

| File | Use | Licence text |
|---|---|---|
| `crates/avenue-ui/assets/fonts/Figtree.ttf` | Built into the game (the HTML UI's base font) | `crates/avenue-ui/assets/fonts/Figtree-OFL.txt` |
| `crates/avenue-ui-blitz/tests/fonts/Figtree-Regular.otf`, `figtree.woff`, `figtree.woff2` | Test fixtures only | `crates/avenue-ui-blitz/tests/fonts/Figtree-OFL.txt` |

## Barlow Semi Condensed font

- Source: https://github.com/jpt/barlow
- Copyright 2017 The Barlow Project Authors
- Licence: SIL Open Font License 1.1 (https://openfontlicense.org);
  `crates/avenue-ui/assets/themes/console/fonts/OFL-Barlow.txt`

`BarlowSemiCondensed-Medium.ttf` and `BarlowSemiCondensed-SemiBold.ttf` in
`crates/avenue-ui/assets/themes/console/fonts/` are built into the game for the `console` UI theme.

## zlib headers

- Source: https://zlib.net (verbatim copies from the zlib bundled in the `libz-sys` 1.1.33 crate)
- Copyright (C) 1995-2026 Jean-loup Gailly and Mark Adler
- Licence: zlib (https://zlib.net/zlib_license.html); the licence text is kept at the top of `zlib.h`

`.cargo/msvc-include/zlib.h` and `.cargo/msvc-include/zconf.h` are used only to build the bundled libpng of
`freetype-sys` with MSVC.

## IJG libjpeg 6a

- Source: https://ijg.org (`jpegsrc.v6a.tar.gz`, release "6a  7-Feb-96"), vendored in `crates/av-image/vendor/jpeg-6a/`
- Copyright (C) 1991-1996, Thomas G. Lane
- Licence: the IJG licence (the LEGAL ISSUES section of `crates/av-image/vendor/jpeg-6a/README`, reproduced below)

This software is based in part on the work of the Independent JPEG Group.

Avenue compiles the library sources only (no tools, tests or documentation; `jdatasrc.c` and `jdatadst.c` are
replaced by the stream functions in `crates/av-image/vendor/glue/`). Changes to the original files:

- `jconfig.h` is new (IJG ships `jconfig.doc` for ports to write it): ANSI C, and `INT32` pinned to 64 bits on every
  target so the IDCT and Huffman intermediates keep one width on LP64 and LLP64 systems.
- `jdhuff.c`, `jdphuff.c`, `jdhuff.h`: 6a does not reject DC Huffman categories above 15. The `extend_test` /
  `extend_offset` tables are extended to 256 entries and `GET_BITS` masks its shift counts, so a file with such a
  table decodes deterministically on every platform.
- Every external symbol is renamed with a `gimex_` prefix (`crates/av-image/vendor/glue/gimex_prefix.h`).

```text
LEGAL ISSUES
============

In plain English:

1. We don't promise that this software works.  (But if you find any bugs,
   please let us know!)
2. You can use this software for whatever you want.  You don't have to pay us.
3. You may not pretend that you wrote this software.  If you use it in a
   program, you must acknowledge somewhere in your documentation that
   you've used the IJG code.

In legalese:

The authors make NO WARRANTY or representation, either express or implied,
with respect to this software, its quality, accuracy, merchantability, or
fitness for a particular purpose.  This software is provided "AS IS", and you,
its user, assume the entire risk as to its quality and accuracy.

This software is copyright (C) 1991-1996, Thomas G. Lane.
All Rights Reserved except as specified below.

Permission is hereby granted to use, copy, modify, and distribute this
software (or portions thereof) for any purpose, without fee, subject to these
conditions:
(1) If any part of the source code for this software is distributed, then this
README file must be included, with this copyright and no-warranty notice
unaltered; and any additions, deletions, or changes to the original files
must be clearly indicated in accompanying documentation.
(2) If only executable code is distributed, then the accompanying
documentation must state that "this software is based in part on the work of
the Independent JPEG Group".
(3) Permission for use of this software is granted only if the user accepts
full responsibility for any undesirable consequences; the authors accept
NO LIABILITY for damages of any kind.

These conditions apply to any software derived from or based on the IJG code,
not just to the unmodified library.  If you use our work, you ought to
acknowledge us.

Permission is NOT granted for the use of any IJG author's name or company name
in advertising or publicity relating to this software or products derived from
it.  This software may be referred to only as "the Independent JPEG Group's
software".

We specifically permit and encourage the use of this software as the basis of
commercial products, provided that all warranty or liability claims are
assumed by the product vendor.


ansi2knr.c is included in this distribution by permission of L. Peter Deutsch,
sole proprietor of its copyright holder, Aladdin Enterprises of Menlo Park, CA.
ansi2knr.c is NOT covered by the above copyright and conditions, but instead
by the usual distribution terms of the Free Software Foundation; principally,
that you must include source code if you redistribute it.  (See the file
ansi2knr.c for full details.)  However, since ansi2knr.c is not needed as part
of any program generated from the IJG code, this does not limit you more than
the foregoing paragraphs do.

The configuration script "configure" was produced with GNU Autoconf.  It
is copyright by the Free Software Foundation but is freely distributable.

It appears that the arithmetic coding option of the JPEG spec is covered by
patents owned by IBM, AT&T, and Mitsubishi.  Hence arithmetic coding cannot
legally be used without obtaining one or more licenses.  For this reason,
support for arithmetic coding has been removed from the free JPEG software.
(Since arithmetic coding provides only a marginal gain over the unpatented
Huffman mode, it is unlikely that very many implementations will support it.)
So far as we are aware, there are no patent restrictions on the remaining
code.

WARNING: Unisys has begun to enforce their patent on LZW compression against
GIF encoders and decoders.  You will need a license from Unisys to use the
included rdgif.c or wrgif.c files in a commercial or shareware application.
At this time, Unisys is not enforcing their patent against freeware, so
distribution of this package remains legal.  However, we intend to remove
GIF support from the IJG package as soon as a suitable replacement format
becomes reasonably popular.

We are required to state that
    "The Graphics Interchange Format(c) is the Copyright property of
    CompuServe Incorporated.  GIF(sm) is a Service Mark property of
    CompuServe Incorporated."
```

## libpng 1.0.5

- Source: http://www.libpng.org (`libpng-1.0.5.tar.gz`), vendored in `crates/av-image/vendor/libpng-1.0.5/`
- Copyright (c) 1995, 1996 Guy Eric Schalnat, Group 42, Inc.; (c) 1996, 1997 Andreas Dilger;
  (c) 1998, 1999 Glenn Randers-Pehrson
- Licence: the libpng licence (`crates/av-image/vendor/libpng-1.0.5/LICENSE`, reproduced below)

Changes to the original files: `pngconf.h` defines `png_uint_32`/`png_int_32` as 32-bit `unsigned int`/`int` on every
target, and `TARGET_OS_MAC` no longer selects the classic Mac OS code paths. Every external symbol is renamed with a
`gimex_` prefix.

```text
COPYRIGHT NOTICE:

Copyright (c) 1995, 1996 Guy Eric Schalnat, Group 42, Inc.
(libpng versions 0.5, May 1995, through 0.89c, May 1996)
Copyright (c) 1996, 1997 Andreas Dilger
(libpng versions 0.90, December 1996, through 0.96, May 1997)
Copyright (c) 1998, 1999 Glenn Randers-Pehrson
(libpng versions 0.97, January 1998, through 1.0.5, October 15, 1999)

For the purposes of this copyright and license, "Contributing Authors"
is defined as the following set of individuals:

   John Bowler
   Kevin Bracey
   Sam Bushell
   Andreas Dilger
   Magnus Holmgren
   Tom Lane
   Dave Martindale
   Glenn Randers-Pehrson
   Greg Roelofs
   Guy Eric Schalnat
   Paul Schmidt
   Tom Tanner
   Willem van Schaik
   Tim Wegner

The PNG Reference Library is supplied "AS IS".  The Contributing Authors
and Group 42, Inc. disclaim all warranties, expressed or implied,
including, without limitation, the warranties of merchantability and of
fitness for any purpose.  The Contributing Authors and Group 42, Inc.
assume no liability for direct, indirect, incidental, special, exemplary,
or consequential damages, which may result from the use of the PNG
Reference Library, even if advised of the possibility of such damage.

Permission is hereby granted to use, copy, modify, and distribute this
source code, or portions hereof, for any purpose, without fee, subject
to the following restrictions:

 1. The origin of this source code must not be
    misrepresented.

 2. Altered versions must be plainly marked as such
    and must not be misrepresented as being the
    original source.

 3. This Copyright notice may not be removed or
    altered from any source or altered source
    distribution.

The Contributing Authors and Group 42, Inc. specifically permit, without
fee, and encourage the use of this source code as a component to
supporting the PNG file format in commercial products.  If you use this
source code in a product, acknowledgment is not required but would be
appreciated.

A "png_get_copyright" function is available, for convenient use in "about"
boxes and the like:

   printf("%s",png_get_copyright(NULL));

Also, the PNG logo (in PNG format, of course) is supplied in the
file "pngnow.png".

Libpng is OSI Certified Open Source Software.  OSI Certified is a
certification mark of the Open Source Initiative.

Glenn Randers-Pehrson
randeg@alum.rpi.edu
October 15, 1999
```

## zlib 1.1.3

- Source: https://zlib.net (`zlib-1.1.3.tar.gz`, July 9th, 1998), vendored in `crates/av-image/vendor/zlib-1.1.3/`
- Copyright (C) 1995-1998 Jean-loup Gailly and Mark Adler
- Licence: zlib (the notice at the top of `crates/av-image/vendor/zlib-1.1.3/zlib.h`, reproduced below)

Changes to the original files: `zconf.h` defines `uLong` as a 32-bit `unsigned int`, `deflate.h` makes `block_start`
an `int` and `zutil.h` makes `ulg` an `unsigned long long`, so the integer widths are the same on every target;
`TARGET_OS_MAC` no longer selects the classic Mac OS code paths. Every external symbol is renamed with a `gimex_`
prefix.

```text
Copyright (C) 1995-1998 Jean-loup Gailly and Mark Adler

This software is provided 'as-is', without any express or implied
warranty.  In no event will the authors be held liable for any damages
arising from the use of this software.

Permission is granted to anyone to use this software for any purpose,
including commercial applications, and to alter it and redistribute it
freely, subject to the following restrictions:

1. The origin of this software must not be misrepresented; you must not
   claim that you wrote the original software. If you use this software
   in a product, an acknowledgment in the product documentation would be
   appreciated but is not required.
2. Altered source versions must be plainly marked as such, and must not be
   misrepresented as being the original software.
3. This notice may not be removed or altered from any source distribution.

Jean-loup Gailly        Mark Adler
jloup@gzip.org          madler@alumni.caltech.edu
```
