/* jconfig.h for the vendored IJG libjpeg 6a (not part of the IJG distribution,
 * which ships jconfig.doc and expects every port to write this file).
 *
 * ANSI C configuration. The one thing pinned here is the width of INT32: on
 * LP64 the stock "typedef long INT32" makes every INT32 intermediate (IDCT,
 * colour tables, Huffman bit buffers) 64 bits wide, and the game's images are
 * decoded with those widths. Defining XMD_H makes
 * jmorecfg.h skip its own INT16/INT32 typedefs, and the ones below keep the
 * same widths on LLP64 targets (64-bit Windows), where "long" is 32 bits.
 */

#define HAVE_PROTOTYPES
#define HAVE_UNSIGNED_CHAR
#define HAVE_UNSIGNED_SHORT
#undef CHAR_IS_UNSIGNED
#define HAVE_STDDEF_H
#define HAVE_STDLIB_H
#undef NEED_BSD_STRINGS
#undef NEED_SYS_TYPES_H
#undef NEED_FAR_POINTERS
#undef NEED_SHORT_EXTERNAL_NAMES
#undef INCOMPLETE_TYPES_BROKEN

#ifndef XMD_H
#define XMD_H
typedef short INT16;
typedef long long INT32;
#endif

#ifdef JPEG_INTERNALS
#undef RIGHT_SHIFT_IS_UNSIGNED
#endif
