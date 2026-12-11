/* GIMEX PNG codec over libpng 1.0.5 and zlib 1.1.3: PNG_open, PNG_info,
 * PNG_read, PNG_read_gimex, PNG_write and PNG_write_gimex (pngread.c,
 * pngwrite.c). They call libpng in the order the game's image layer expects.
 */
#include <stdlib.h>
#include "png.h"
#include "gimex_glue.h"

int gimex_out_write(gimex_out *out, const void *buf, int n)
{
    if (n < 0)
        return 0;
    if (out->len + (size_t)n > out->cap) {
        size_t cap = (out->len + (size_t)n) * 2 + 4096;
        unsigned char *p = (unsigned char *)realloc(out->data, cap);
        if (p == NULL)
            return 0;
        out->data = p;
        out->cap = cap;
    }
    if (n)
        memcpy(out->data + out->len, buf, (size_t)n);
    out->len += (size_t)n;
    return n;
}

void gimex_out_free(gimex_out *out)
{
    free(out->data);
    out->data = NULL;
    out->len = out->cap = 0;
}

/* PNGREAD_malloc / PNGREAD_free / PNGWRITE_malloc / PNGWRITE_free: galloc, gfree. */
static png_voidp gx_png_malloc(png_structp png_ptr, png_size_t size)
{
    (void)png_ptr;
    return malloc(size ? size : 1);
}

static void gx_png_free(png_structp png_ptr, png_voidp ptr)
{
    (void)png_ptr;
    free(ptr);
}

/* PNG_read_warning_fn / PNG_write_warning_fn: empty. */
static void gx_png_warning(png_structp png_ptr, png_const_charp message)
{
    (void)png_ptr;
    (void)message;
}

/* PNG_read_data: a short read is a libpng error. */
static void gx_png_read_data(png_structp png_ptr, png_bytep data, png_size_t length)
{
    gx_reader *s = (gx_reader *)png_get_io_ptr(png_ptr);
    if (gx_read(s, data, (int)length) != (int)length)
        png_error(png_ptr, "Read Error");
}

static void gx_png_write_data(png_structp png_ptr, png_bytep data, png_size_t length)
{
    gimex_out *s = (gimex_out *)png_get_io_ptr(png_ptr);
    if (gimex_out_write(s, data, (int)length) != (int)length)
        png_error(png_ptr, "Write Error");
}

static void gx_png_flush_data(png_structp png_ptr)
{
    (void)png_ptr;
}

/* PNG_open up to png_read_info. Returns 0 when libpng raises an error. */
static int gx_png_begin(gx_reader *rd, png_structp *png_out, png_infop *info_out)
{
    png_structp png_ptr;
    png_infop info_ptr;

    *png_out = NULL;
    *info_out = NULL;
    png_ptr = png_create_read_struct_2(PNG_LIBPNG_VER_STRING, NULL, NULL, gx_png_warning, NULL, gx_png_malloc, gx_png_free);
    if (png_ptr == NULL)
        return 0;
    *png_out = png_ptr;
    info_ptr = png_create_info_struct(png_ptr);
    *info_out = info_ptr;
    if (info_ptr == NULL) {
        png_destroy_read_struct(png_out, NULL, NULL);
        return 0;
    }
    png_set_read_fn(png_ptr, rd, gx_png_read_data);
    if (setjmp(png_ptr->jmpbuf)) {
        png_destroy_read_struct(png_out, info_out, NULL);
        return 0;
    }
    rd->pos = 0;
    png_read_info(png_ptr, info_ptr);
    return 1;
}

/* PNG_open: 1 frame when png_read_info succeeds. */
int gimex_png_open(const unsigned char *data, unsigned len)
{
    gx_reader rd;
    png_structp png_ptr;
    png_infop info_ptr;

    rd.data = data;
    rd.len = len;
    rd.pos = 0;
    if (!gx_png_begin(&rd, &png_ptr, &info_ptr))
        return 0;
    png_destroy_read_struct(&png_ptr, &info_ptr, NULL);
    return 1;
}

/* PNG_info on the structures PNG_open left. Returns 0 for no GINFO (open
 * failed, or a palette image without palette entries). */
int gimex_png_info(const unsigned char *data, unsigned len, unsigned char *ginfo)
{
    gx_reader rd;
    png_structp png_ptr;
    png_infop info_ptr;
    int color_type, depth, src, chan, alpha, count, i, result = 1;
    union { unsigned u; float f; } scale;

    rd.data = data;
    rd.len = len;
    rd.pos = 0;
    if (!gx_png_begin(&rd, &png_ptr, &info_ptr))
        return 0;

    memset(ginfo, 0, GINFO_SIZE);
    color_type = info_ptr->color_type;
    depth = info_ptr->bit_depth;
    if (color_type == 3 || color_type == 0)
        src = depth < 8 ? depth : 8;
    else if (color_type == 2)
        src = 24;
    else
        src = 32;
    chan = color_type == 3 ? 8 : depth;
    alpha = (color_type & 4) ? chan : 0;
    gi_put(ginfo, GI_MAGIC, 0x00504E47);
    gi_put(ginfo, GI_SIZE, GINFO_SIZE);
    gi_put(ginfo, GI_VERSION, 345);
    gi_put(ginfo, GI_WIDTH, (int)info_ptr->width);
    gi_put(ginfo, GI_HEIGHT, (int)info_ptr->height);
    gi_put(ginfo, GI_QUALITY, 100);
    gi_put(ginfo, GI_ALPHABITS, alpha);
    gi_put(ginfo, GI_REDBITS, chan);
    gi_put(ginfo, GI_GREENBITS, chan);
    gi_put(ginfo, GI_BLUEBITS, chan);
    gi_put(ginfo, GI_BPP, src < 9 ? 8 : 32);
    gi_put(ginfo, GI_SRCBPP, src);
    gi_put(ginfo, GI_PALCOUNT, 0);
    scale.u = 0x3d214285u; /* the game's constant, 1 / 25.4 */
    gi_putf(ginfo, GI_DPI, (float)(unsigned)png_get_x_pixels_per_meter(png_ptr, info_ptr) * scale.f);
    if (src <= 8) {
        if (info_ptr->color_type == 0) {
            count = 1 << src;
            gi_put(ginfo, GI_PALCOUNT, count);
            for (i = 0; i < count; i++) {
                unsigned char v = (unsigned char)(i * 255 / (count - 1));
                ginfo[GI_PALETTE + i * 4 + 2] = v;
                ginfo[GI_PALETTE + i * 4 + 1] = v;
                ginfo[GI_PALETTE + i * 4] = v;
                ginfo[GI_PALETTE + i * 4 + 3] = 255;
            }
        } else {
            count = info_ptr->num_palette;
            gi_put(ginfo, GI_PALCOUNT, count);
            if (count == 0) {
                result = 0;
            } else {
                png_bytep trans = NULL;
                int num_trans = 0;
                png_color_16p trans_values = NULL;
                if (png_get_tRNS(png_ptr, info_ptr, &trans, &num_trans, &trans_values) != 0)
                    gi_put(ginfo, GI_ALPHABITS, 8);
                else
                    trans = NULL;
                /* The count is re-read from the GINFO on every pass, and
                 * entries past the 256th are written over the fields that
                 * follow the palette, the count's own included. */
                for (i = 0; i < gi_get(ginfo, GI_PALCOUNT); i++) {
                    long e = GI_PALETTE + (long)i * 4;
                    gi_putb(ginfo, e + 2, info_ptr->palette[i].red);
                    gi_putb(ginfo, e + 1, info_ptr->palette[i].green);
                    gi_putb(ginfo, e, info_ptr->palette[i].blue);
                    gi_putb(ginfo, e + 3, (trans != NULL && i < num_trans) ? trans[i] : 255);
                    if (i + 1 >= (int)info_ptr->num_palette)
                        break; /* never read past libpng's palette */
                }
            }
        }
    }
    png_destroy_read_struct(&png_ptr, &info_ptr, NULL);
    return result;
}

/* PNG_read_gimex: the rows. */
static int gx_png_read_gimex(const unsigned char *ginfo, png_infop info_ptr, png_structp png_ptr, gx_pixels *out, int stride, png_bytep *volatile *rows_out, png_bytep volatile *buf_out)
{
    png_bytep *rows;
    png_bytep buf;
    long height = (long)png_ptr->height;
    long ginfo_height = gi_get(ginfo, GI_HEIGHT);
    long ginfo_width = gi_get(ginfo, GI_WIDTH);
    size_t rowbytes = info_ptr->rowbytes;
    long x, y;

    if (setjmp(png_ptr->jmpbuf))
        return 0;
    /* libpng fills `height` rows of `rowbytes` bytes whatever the GINFO says. */
    rows = (png_bytep *)malloc((size_t)(height > 0 ? height : 1) * sizeof(png_bytep));
    if (rows == NULL)
        return 1;
    *rows_out = rows;
    buf = (png_bytep)calloc((size_t)(height > 0 ? height : 1), rowbytes ? rowbytes : 1);
    if (buf == NULL)
        return 1;
    *buf_out = buf;
    for (y = 0; y < height; y++)
        rows[y] = buf + (size_t)y * rowbytes;
    png_read_image(png_ptr, rows);
    if (gi_get(ginfo, GI_BPP) == 32) {
        for (y = 0; y < ginfo_height && y < height; y++) {
            png_bytep src = rows[y];
            long long base = (long long)y * stride;
            if (info_ptr->color_type == 6) {
                for (x = 0; x < ginfo_width && (size_t)(x * 4 + 3) < rowbytes; x++) {
                    gx_put(out, base + x * 4 + 2, src[x * 4]);
                    gx_put(out, base + x * 4 + 1, src[x * 4 + 1]);
                    gx_put(out, base + x * 4, src[x * 4 + 2]);
                    gx_put(out, base + x * 4 + 3, src[x * 4 + 3]);
                }
            } else if (info_ptr->color_type == 2) {
                for (x = 0; x < ginfo_width && (size_t)(x * 3 + 2) < rowbytes; x++) {
                    gx_put(out, base + x * 4 + 2, src[x * 3]);
                    gx_put(out, base + x * 4 + 1, src[x * 3 + 1]);
                    gx_put(out, base + x * 4, src[x * 3 + 2]);
                    gx_put(out, base + x * 4 + 3, 255);
                }
            }
        }
    } else {
        /* The game hands libpng the destination rows themselves. */
        for (y = 0; y < height; y++) {
            long long base = (long long)y * stride;
            for (x = 0; (size_t)x < rowbytes; x++)
                gx_put(out, base + x, rows[y][x]);
        }
    }
    return 1;
}

/* PNG_read. */
int gimex_png_read(const unsigned char *data, unsigned len, const unsigned char *ginfo, unsigned char *dst, size_t dst_len, int stride)
{
    gx_reader rd;
    gx_pixels out;
    png_structp png_ptr;
    png_infop info_ptr;
    png_bytep *volatile rows = NULL;
    png_bytep volatile buf = NULL;
    volatile int result = 0;

    rd.data = data;
    rd.len = len;
    rd.pos = 0;
    out.bits = dst;
    out.len = dst_len;
    png_ptr = png_create_read_struct_2(PNG_LIBPNG_VER_STRING, NULL, NULL, gx_png_warning, NULL, gx_png_malloc, gx_png_free);
    if (png_ptr == NULL)
        return 0;
    info_ptr = png_create_info_struct(png_ptr);
    if (info_ptr == NULL) {
        png_destroy_read_struct(&png_ptr, NULL, NULL);
        return 0;
    }
    png_set_read_fn(png_ptr, &rd, gx_png_read_data);
    if (setjmp(png_ptr->jmpbuf) == 0) {
        rd.pos = 0;
        png_read_info(png_ptr, info_ptr);
        if (info_ptr->bit_depth == 16)
            png_set_strip_16(png_ptr);
        if (info_ptr->bit_depth <= 7)
            png_set_packing(png_ptr);
        if (info_ptr->color_type == 4)
            png_set_gray_to_rgb(png_ptr);
        png_read_update_info(png_ptr, info_ptr);
        result = gx_png_read_gimex(ginfo, info_ptr, png_ptr, &out, stride, &rows, &buf);
    }
    free(buf);
    free(rows);
    png_destroy_read_struct(&png_ptr, &info_ptr, NULL);
    return result;
}

/* PNG_write_gimex: builds the rows libpng compresses. */
static int gx_png_write_gimex(const unsigned char *ginfo, png_infop info_ptr, png_structp png_ptr, const unsigned char *pixels, size_t pixels_len, int stride, png_bytep *volatile *rows_out, png_bytep volatile *buf_out)
{
    png_bytep *rows;
    png_bytep buf;
    int width = gi_get(ginfo, GI_WIDTH);
    int height = gi_get(ginfo, GI_HEIGHT);
    int bpp = gi_get(ginfo, GI_BPP);
    int rowlen, x, y;

    if (setjmp(png_ptr->jmpbuf))
        return 0;
    if (height <= 0 || width <= 0) {
        /* nothing to convert; libpng still gets its (empty) image */
        rows = (png_bytep *)malloc(sizeof(png_bytep));
        if (rows == NULL)
            return 1;
        *rows_out = rows;
        rows[0] = NULL;
        png_write_image(png_ptr, rows);
        return 1;
    }
    rows = (png_bytep *)malloc((size_t)height * sizeof(png_bytep));
    if (rows == NULL)
        return 1;
    *rows_out = rows;
    if (bpp == 32)
        rowlen = (info_ptr->color_type & 4) ? width * 4 : width * 3;
    else
        rowlen = width << ((info_ptr->color_type & 4) >> 2);
    buf = (png_bytep)calloc((size_t)height, (size_t)rowlen);
    if (buf == NULL)
        return 1;
    *buf_out = buf;
    for (y = 0; y < height; y++)
        rows[y] = buf + (size_t)y * (size_t)rowlen;
#define SRC(i) gx_get(pixels, pixels_len, at + (i))
    for (y = 0; y < height; y++) {
        png_bytep dst = rows[y];
        long long at = (long long)y * stride;
        if (bpp == 32) {
            if (info_ptr->color_type & 4) {
                for (x = 0; x < width; x++) {
                    dst[x * 4] = SRC(x * 4LL + 2);
                    dst[x * 4 + 1] = SRC(x * 4LL + 1);
                    dst[x * 4 + 2] = SRC(x * 4LL);
                    dst[x * 4 + 3] = SRC(x * 4LL + 3);
                }
            } else {
                for (x = 0; x < width; x++) {
                    dst[x * 3] = SRC(x * 4LL + 2);
                    dst[x * 3 + 1] = SRC(x * 4LL + 1);
                    dst[x * 3 + 2] = SRC(x * 4LL);
                }
            }
        } else {
            int color_type = info_ptr->color_type;
            if ((color_type | 4) == 4) {
                int bits = gi_get(ginfo, GI_SRCBPP);
                int half = 0, max = 1;
                if (bits <= 0)
                    bits = 1;
                if (bits >= 9)
                    bits = 8;
                if (bits != 1) {
                    max = (1 << bits) - 1;
                    half = (1 << bits) >> 1;
                }
                for (x = 0; x < width; x++) {
                    int v = SRC(x);
                    *dst = (png_byte)((v * 255 + half) / max);
                    if (!(color_type & 4)) {
                        dst++;
                    } else {
                        dst[1] = ginfo[GI_PALETTE + SRC(x) * 4 + 3];
                        dst += 2;
                    }
                }
            } else {
                for (x = 0; x < width; x++)
                    dst[x] = SRC(x);
            }
        }
    }
#undef SRC
    png_write_image(png_ptr, rows);
    return 1;
}

/* PNG_write (first frame of a writer; the caller counts frames). */
int gimex_png_write(const unsigned char *ginfo, const unsigned char *pixels, size_t pixels_len, int stride, gimex_out *out)
{
    png_structp png_ptr;
    png_infop info_ptr;
    png_colorp volatile palette = NULL;
    png_bytep volatile trans = NULL;
    png_bytep *volatile rows = NULL;
    png_bytep volatile buf = NULL;
    volatile int result = 0;

    png_ptr = png_create_write_struct_2(PNG_LIBPNG_VER_STRING, NULL, NULL, gx_png_warning, NULL, gx_png_malloc, gx_png_free);
    if (png_ptr == NULL)
        return 0;
    info_ptr = png_create_info_struct(png_ptr);
    if (info_ptr == NULL) {
        png_destroy_write_struct(&png_ptr, NULL);
        return 0;
    }
    png_set_write_fn(png_ptr, out, gx_png_write_data, gx_png_flush_data);
    if (setjmp(png_ptr->jmpbuf) == 0) {
        int color_type, bit_depth;
        int alpha = gi_get(ginfo, GI_ALPHABITS);
        int count = gi_get(ginfo, GI_PALCOUNT);
        float dpi;
        if (gi_get(ginfo, GI_BPP) == 32) {
            color_type = alpha != 0 ? 6 : 2;
            bit_depth = 8;
        } else {
            int src = gi_get(ginfo, GI_SRCBPP);
            int gray = 1, i;
            bit_depth = src == 1 ? 1 : src == 2 ? 2 : src > 4 ? 8 : 4;
            for (i = 0; i < count; i++) {
                long e = GI_PALETTE + (long)i * 4;
                if (gi_getb(ginfo, e + 2) != gi_getb(ginfo, e + 1) || gi_getb(ginfo, e + 2) != gi_getb(ginfo, e)) {
                    gray = 0;
                    break;
                }
            }
            if (gray) {
                color_type = alpha != 0 ? 4 : 0;
                if (alpha != 0)
                    bit_depth = 8;
            } else {
                png_colorp p = (png_colorp)calloc((size_t)count, 3);
                palette = p;
                color_type = 3;
                for (i = 0; p != NULL && i < count; i++) {
                    long e = GI_PALETTE + (long)i * 4;
                    p[i].red = gi_getb(ginfo, e + 2);
                    p[i].green = gi_getb(ginfo, e + 1);
                    p[i].blue = gi_getb(ginfo, e);
                }
            }
        }
        /* The game fills the info structure by hand, not with png_set_IHDR. */
        info_ptr->width = (png_uint_32)gi_get(ginfo, GI_WIDTH);
        info_ptr->height = (png_uint_32)gi_get(ginfo, GI_HEIGHT);
        info_ptr->bit_depth = (png_byte)bit_depth;
        info_ptr->color_type = (png_byte)color_type;
        if (color_type == 3) {
            info_ptr->valid |= PNG_INFO_PLTE;
            info_ptr->palette = palette;
            info_ptr->num_palette = (png_uint_16)count;
            if (alpha > 0) {
                png_bytep t = (png_bytep)calloc(((size_t)count * 8) & 0x7fff8, 1);
                if (t != NULL) {
                    int i;
                    for (i = 0; i < (int)info_ptr->num_palette; i++)
                        t[i] = gi_getb(ginfo, GI_PALETTE + (long)i * 4 + 3);
                    png_set_tRNS(png_ptr, info_ptr, t, info_ptr->num_palette, NULL);
                    trans = t;
                }
            }
        }
        dpi = gi_getf(ginfo, GI_DPI);
        if (dpi != 0.0f) { /* NaN takes this branch too, as in the game */
            union { unsigned u; float f; } scale;
            int ppm;
            scale.u = 0x3d214285u;
            ppm = gx_f2i(dpi / scale.f);
            png_set_pHYs(png_ptr, info_ptr, (png_uint_32)ppm, (png_uint_32)ppm, 1);
        }
        png_write_info(png_ptr, info_ptr);
        if (info_ptr->bit_depth <= 7)
            png_set_packing(png_ptr);
        result = gx_png_write_gimex(ginfo, info_ptr, png_ptr, pixels, pixels_len, stride, &rows, &buf);
        /* png_write_end fails when no row was written ("No IDATs written into
         * file": a frame without rows). In the game the error then jumps to
         * the context PNG_write_gimex saved, a function that has returned by
         * then; what comes out of that is PNG_write carrying on after its
         * png_write_end call with its saved registers replaced by stale stack
         * words: the file ends without IEND, the write reports success (the
         * result register holds a non-zero leftover) and the handle's frame
         * counter is not the one incremented, so the handle takes another
         * frame. That outcome is result 2 here.
         */
        if (setjmp(png_ptr->jmpbuf) == 0)
            png_write_end(png_ptr, info_ptr);
        else
            result = 2;
    }
    free(buf);
    free(rows);
    free(trans);
    free(palette);
    png_destroy_write_struct(&png_ptr, &info_ptr);
    return result;
}
