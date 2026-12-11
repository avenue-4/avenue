/* GIMEX glue over the vendored libraries: the C side of av-image's JPEG and PNG
 * codecs. gimex_jpg.c and gimex_png.c implement the image layer's codec
 * entry points (jpgread.c, jpgwrite.c, pngread.c, pngwrite.c) over IJG
 * libjpeg 6a and libpng 1.0.5, calling them in the order the game's image
 * files need.
 *
 * Frames are described by a raw GINFO: the 10864-byte structure of the
 * original, fields at their original offsets, little-endian. Rust converts it
 * to and from av_image::GimexInfo. Because the layout is the original's, palette
 * entries past the 256th land on the same GINFO fields they overwrite in the
 * game. Input streams are memory blocks read the way gread() reads a GSTREAM;
 * output goes to a growable block. Pixel buffers come with their length and
 * every access is bounds-checked: out-of-range writes are dropped, out-of-range
 * reads give 0.
 */
#ifndef GIMEX_GLUE_H
#define GIMEX_GLUE_H

#include <stddef.h>
#include <string.h>

#define GINFO_SIZE 10864

/* GINFO field offsets. */
#define GI_MAGIC 0x0
#define GI_SIZE 0x4
#define GI_VERSION 0x8
#define GI_FRAME 0xc
#define GI_WIDTH 0x10
#define GI_HEIGHT 0x14
#define GI_BPP 0x18
#define GI_SRCBPP 0x1c
#define GI_PALSTART 0x20
#define GI_PALCOUNT 0x24
#define GI_PALETTE 0x28 /* 256 entries of B, G, R, A */
#define GI_VARIANT 0x428
#define GI_COMPRESSION 0x42c
#define GI_QUALITY 0x430
#define GI_FILELEN 0x434
#define GI_ALPHABITS 0x438
#define GI_REDBITS 0x43c
#define GI_GREENBITS 0x440
#define GI_BLUEBITS 0x444
#define GI_DPI 0x2a5c

static int gi_get(const unsigned char *g, int off)
{
    return (int)((unsigned)g[off] | (unsigned)g[off + 1] << 8 | (unsigned)g[off + 2] << 16 | (unsigned)g[off + 3] << 24);
}

static void gi_put(unsigned char *g, int off, int value)
{
    unsigned v = (unsigned)value;
    g[off] = (unsigned char)v;
    g[off + 1] = (unsigned char)(v >> 8);
    g[off + 2] = (unsigned char)(v >> 16);
    g[off + 3] = (unsigned char)(v >> 24);
}

static float gi_getf(const unsigned char *g, int off)
{
    union { unsigned u; float f; } c;
    c.u = (unsigned)gi_get(g, off);
    return c.f;
}

static void gi_putf(unsigned char *g, int off, float value)
{
    union { unsigned u; float f; } c;
    c.f = value;
    gi_put(g, off, (int)c.u);
}

/* One byte of GINFO, dropped when it falls outside the structure (the
 * original writes past its allocation there). */
static void gi_putb(unsigned char *g, long off, unsigned char value)
{
    if (off >= 0 && off < GINFO_SIZE)
        g[off] = value;
}

static unsigned char gi_getb(const unsigned char *g, long off)
{
    return off >= 0 && off < GINFO_SIZE ? g[off] : 0;
}

/* (int)f the way the game's x86-64 code converts (cvttss2si): out-of-range
 * values and NaN give INT_MIN on every target. */
static int gx_f2i(float f)
{
    if (!(f >= -2147483648.0f && f < 2147483648.0f))
        return (int)0x80000000u;
    return (int)f;
}

/* A GSTREAM opened for reading. */
typedef struct {
    const unsigned char *data;
    unsigned len;
    unsigned pos;
} gx_reader;

/* gread(): reads up to n bytes, returns the count (0 for n < 0). */
static int gx_read(gx_reader *s, void *buf, int n)
{
    unsigned left, take;
    if (n < 0)
        return 0;
    left = s->pos < s->len ? s->len - s->pos : 0;
    take = (unsigned)n < left ? (unsigned)n : left;
    if (take)
        memcpy(buf, s->data + s->pos, take);
    s->pos += take;
    return (int)take;
}

/* A GSTREAM opened for writing (append only: neither writer seeks). */
typedef struct {
    unsigned char *data;
    size_t len;
    size_t cap;
} gimex_out;

/* A pixel buffer with its length; rows are `stride` bytes apart. */
typedef struct {
    unsigned char *bits;
    size_t len;
} gx_pixels;

static void gx_put(gx_pixels *p, long long off, unsigned char v)
{
    if (off >= 0 && (unsigned long long)off < p->len)
        p->bits[off] = v;
}

static unsigned char gx_get(const unsigned char *bits, size_t len, long long off)
{
    return off >= 0 && (unsigned long long)off < len ? bits[off] : 0;
}

int gimex_jpg_info(const unsigned char *data, unsigned len, unsigned char *ginfo);
int gimex_jpg_read(const unsigned char *data, unsigned len, const unsigned char *ginfo, unsigned char *dst, size_t dst_len, int stride);
int gimex_jpg_write(const unsigned char *ginfo, const unsigned char *pixels, size_t pixels_len, int stride, gimex_out *out);

int gimex_png_open(const unsigned char *data, unsigned len);
int gimex_png_info(const unsigned char *data, unsigned len, unsigned char *ginfo);
int gimex_png_read(const unsigned char *data, unsigned len, const unsigned char *ginfo, unsigned char *dst, size_t dst_len, int stride);
int gimex_png_write(const unsigned char *ginfo, const unsigned char *pixels, size_t pixels_len, int stride, gimex_out *out);

int gimex_out_write(gimex_out *out, const void *buf, int n);
void gimex_out_free(gimex_out *out);

#endif
