/* GIMEX JPEG codec over IJG libjpeg 6a: JPG_info, JPG_read and JPG_write
 * (jpgread.c, jpgwrite.c). They call libjpeg in the order the game's image
 * layer expects, through GSTREAM source and destination managers
 * (jdatasrc.c / jdatadst.c with fread/fwrite replaced by gread/gwrite).
 */
#include <stdio.h>
#include <stdlib.h>
#include <setjmp.h>
#include "jpeglib.h"
#include "jerror.h"
#include "gimex_glue.h"

/* jpeg_error_mgr followed by the jmp_buf, as in the game's my_error_mgr. The
 * GIMEXARGB flag is a global (JPGreadgimexmarker) in the game, guarded by
 * GIMEX's module lock; it lives here so decoders can run on any thread. */
struct gx_error_mgr {
    struct jpeg_error_mgr pub;
    jmp_buf setjmp_buffer;
    int gimex_marker;
};

/* my_error_exit / JPG_error_exit: jump back to the caller. (The writer's
 * handler prints the message to stderr first; that is not reproduced.) */
static void gx_error_exit(j_common_ptr cinfo)
{
    longjmp(((struct gx_error_mgr *)cinfo->err)->setjmp_buffer, 1);
}

static void gx_output_message(j_common_ptr cinfo)
{
    (void)cinfo;
}

/* ---- source manager (the game's jpeg_stdio_src over a GSTREAM) ---- */

#define INPUT_BUF_SIZE 4096

typedef struct {
    struct jpeg_source_mgr pub;
    gx_reader *infile;
    JOCTET *buffer;
    boolean start_of_file;
} gx_source_mgr;

static void gx_init_source(j_decompress_ptr cinfo)
{
    ((gx_source_mgr *)cinfo->src)->start_of_file = TRUE;
}

static boolean gx_fill_input_buffer(j_decompress_ptr cinfo)
{
    gx_source_mgr *src = (gx_source_mgr *)cinfo->src;
    size_t nbytes = (size_t)gx_read(src->infile, src->buffer, INPUT_BUF_SIZE);
    if (nbytes == 0) {
        if (src->start_of_file)
            ERREXIT(cinfo, JERR_INPUT_EMPTY);
        WARNMS(cinfo, JWRN_JPEG_EOF);
        src->buffer[0] = (JOCTET)0xFF;
        src->buffer[1] = (JOCTET)JPEG_EOI;
        nbytes = 2;
    }
    src->pub.next_input_byte = src->buffer;
    src->pub.bytes_in_buffer = nbytes;
    src->start_of_file = FALSE;
    return TRUE;
}

static void gx_skip_input_data(j_decompress_ptr cinfo, long num_bytes)
{
    gx_source_mgr *src = (gx_source_mgr *)cinfo->src;
    if (num_bytes > 0) {
        while (num_bytes > (long)src->pub.bytes_in_buffer) {
            num_bytes -= (long)src->pub.bytes_in_buffer;
            (void)gx_fill_input_buffer(cinfo);
        }
        src->pub.next_input_byte += (size_t)num_bytes;
        src->pub.bytes_in_buffer -= (size_t)num_bytes;
    }
}

static void gx_term_source(j_decompress_ptr cinfo)
{
    (void)cinfo;
}

static void gx_jpeg_src(j_decompress_ptr cinfo, gx_reader *infile)
{
    gx_source_mgr *src;
    if (cinfo->src == NULL) {
        cinfo->src = (struct jpeg_source_mgr *)(*cinfo->mem->alloc_small)((j_common_ptr)cinfo, JPOOL_PERMANENT, sizeof(gx_source_mgr));
        src = (gx_source_mgr *)cinfo->src;
        src->buffer = (JOCTET *)(*cinfo->mem->alloc_small)((j_common_ptr)cinfo, JPOOL_PERMANENT, INPUT_BUF_SIZE * sizeof(JOCTET));
    }
    src = (gx_source_mgr *)cinfo->src;
    src->pub.init_source = gx_init_source;
    src->pub.fill_input_buffer = gx_fill_input_buffer;
    src->pub.skip_input_data = gx_skip_input_data;
    src->pub.resync_to_restart = jpeg_resync_to_restart;
    src->pub.term_source = gx_term_source;
    src->infile = infile;
    src->pub.bytes_in_buffer = 0;
    src->pub.next_input_byte = NULL;
}

/* JPGmarkerparser: the APP13 processor. A marker whose length field is at
 * least 11 and whose data starts with "GIMEXARGB" marks the file as four raw
 * A, R, G, B components. (Shorter markers compare an uninitialised buffer in
 * the game; here it is zeroed.) */
static boolean gx_marker_parser(j_decompress_ptr cinfo)
{
    struct jpeg_source_mgr *src = cinfo->src;
    const JOCTET *next = src->next_input_byte;
    size_t avail = src->bytes_in_buffer;
    int length, i, c;
    char id[9];

/* jdmarker.c's INPUT_BYTE: refill when empty, FALSE when the source suspends */
#define GX_INPUT_BYTE(v) \
    do { \
        if (avail == 0) { \
            if (!(*src->fill_input_buffer)(cinfo)) \
                return FALSE; \
            next = src->next_input_byte; \
            avail = src->bytes_in_buffer; \
        } \
        avail--; \
        (v) = *next++; \
    } while (0)

    memset(id, 0, sizeof id);
    GX_INPUT_BYTE(c);
    length = c << 8;
    GX_INPUT_BYTE(c);
    length |= c;
    if (length >= 11) {
        for (i = 0; i < 9; i++) {
            GX_INPUT_BYTE(c);
            id[i] = (char)c;
        }
        length -= 11;
    } else {
        length -= 2;
    }
    if (strncmp(id, "GIMEXARGB", 9) == 0)
        ((struct gx_error_mgr *)cinfo->err)->gimex_marker = 1;
    src->next_input_byte = next;
    src->bytes_in_buffer = avail;
    if (length > 0)
        (*cinfo->src->skip_input_data)(cinfo, (long)length);
    return TRUE;
#undef GX_INPUT_BYTE
}

static void gx_start(struct jpeg_decompress_struct *cinfo, struct gx_error_mgr *jerr)
{
    cinfo->err = jpeg_std_error(&jerr->pub);
    jerr->pub.error_exit = gx_error_exit;
    jerr->pub.output_message = gx_output_message;
    jerr->gimex_marker = 0;
}

/* JPG_info: decodes the whole image to describe it. Returns 0 (no GINFO) when
 * libjpeg raises an error. */
int gimex_jpg_info(const unsigned char *data, unsigned len, unsigned char *ginfo)
{
    struct jpeg_decompress_struct cinfo;
    struct gx_error_mgr jerr;
    gx_reader rd;
    JSAMPARRAY buffer;
    int marker, width, comps, height, i;
    float dpi;

    rd.data = data;
    rd.len = len;
    rd.pos = 0;
    gx_start(&cinfo, &jerr);
    if (setjmp(jerr.setjmp_buffer)) {
        jpeg_destroy_decompress(&cinfo);
        return 0;
    }
    jpeg_create_decompress(&cinfo);
    jpeg_set_marker_processor(&cinfo, 0xED, gx_marker_parser);
    gx_jpeg_src(&cinfo, &rd);
    jerr.gimex_marker = 0;
    jpeg_read_header(&cinfo, TRUE);
    marker = jerr.gimex_marker;
    jpeg_start_decompress(&cinfo);
    width = (int)cinfo.output_width;
    comps = cinfo.output_components;
    height = (int)cinfo.output_height;
    dpi = cinfo.density_unit == 0 ? 0.0f : (float)cinfo.X_density;
    buffer = (*cinfo.mem->alloc_sarray)((j_common_ptr)&cinfo, JPOOL_IMAGE, (JDIMENSION)(comps * width), 1);
    while (cinfo.output_scanline < cinfo.output_height)
        jpeg_read_scanlines(&cinfo, buffer, 1);
    jpeg_finish_decompress(&cinfo);
    jpeg_destroy_decompress(&cinfo);

    memset(ginfo, 0, GINFO_SIZE);
    gi_put(ginfo, GI_MAGIC, 0x4A504547);
    gi_put(ginfo, GI_SIZE, GINFO_SIZE);
    gi_put(ginfo, GI_VERSION, 345);
    gi_put(ginfo, GI_FRAME, 0);
    gi_put(ginfo, GI_WIDTH, width);
    gi_put(ginfo, GI_HEIGHT, height);
    gi_put(ginfo, GI_VARIANT, marker);
    gi_put(ginfo, GI_COMPRESSION, 1);
    gi_put(ginfo, GI_QUALITY, 70);
    gi_put(ginfo, GI_ALPHABITS, 0);
    gi_put(ginfo, GI_REDBITS, 8);
    gi_put(ginfo, GI_GREENBITS, 8);
    gi_put(ginfo, GI_BLUEBITS, 8);
    gi_putf(ginfo, GI_DPI, dpi);
    if (comps != 1) {
        gi_put(ginfo, GI_BPP, 32);
        gi_put(ginfo, GI_SRCBPP, 24);
        gi_put(ginfo, GI_PALCOUNT, 0);
        return 1;
    }
    gi_put(ginfo, GI_BPP, 8);
    gi_put(ginfo, GI_SRCBPP, 8);
    gi_put(ginfo, GI_PALCOUNT, 256);
    for (i = 0; i < 256; i++) {
        ginfo[GI_PALETTE + i * 4 + 3] = 255;
        ginfo[GI_PALETTE + i * 4 + 2] = (unsigned char)i;
        ginfo[GI_PALETTE + i * 4 + 1] = (unsigned char)i;
        ginfo[GI_PALETTE + i * 4] = (unsigned char)i;
    }
    return 1;
}

/* JPG_read: rows are stored while the row index is below the GINFO height,
 * `stride` bytes apart. */
int gimex_jpg_read(const unsigned char *data, unsigned len, const unsigned char *ginfo, unsigned char *dst, size_t dst_len, int stride)
{
    struct jpeg_decompress_struct cinfo;
    struct gx_error_mgr jerr;
    gx_reader rd;
    gx_pixels out;
    JSAMPARRAY buffer;
    JSAMPROW row;
    int marker, width, comps, rowlen, y, x;
    long long base;

    rd.data = data;
    rd.len = len;
    rd.pos = 0;
    out.bits = dst;
    out.len = dst_len;
    gx_start(&cinfo, &jerr);
    if (setjmp(jerr.setjmp_buffer)) {
        jpeg_destroy_decompress(&cinfo);
        return 0;
    }
    jpeg_create_decompress(&cinfo);
    jpeg_set_marker_processor(&cinfo, 0xED, gx_marker_parser);
    gx_jpeg_src(&cinfo, &rd);
    jerr.gimex_marker = 0;
    jpeg_read_header(&cinfo, TRUE);
    marker = jerr.gimex_marker;
    if (cinfo.jpeg_color_space == JCS_YCCK)
        cinfo.out_color_space = JCS_CMYK;
    else if (cinfo.jpeg_color_space == JCS_YCbCr)
        cinfo.out_color_space = JCS_RGB;
    jpeg_start_decompress(&cinfo);
    width = (int)cinfo.output_width;
    comps = cinfo.output_components;
    /* The game allocates comps * width samples and its pixel loops read 3 or 4
     * per pixel whatever comps is; the row here is always wide enough and
     * zeroed, so the samples it reads past the row are 0. */
    rowlen = (comps > 4 ? comps : 4) * width;
    buffer = (*cinfo.mem->alloc_sarray)((j_common_ptr)&cinfo, JPOOL_IMAGE, (JDIMENSION)rowlen, 1);
    row = buffer[0];
    memset(row, 0, (size_t)rowlen);
    base = 0;
    if (cinfo.output_height > 0) {
        y = 0;
        do {
            jpeg_read_scanlines(&cinfo, buffer, 1);
            if (y < gi_get(ginfo, GI_HEIGHT)) {
                if ((marker & 1) == 0) {
                    if (cinfo.out_color_space == JCS_CMYK) {
                        for (x = 0; x < width; x++) {
                            unsigned k = row[x * 4 + 3];
                            unsigned c = row[x * 4] + k, m = row[x * 4 + 1] + k, yy = row[x * 4 + 2] + k;
                            gx_put(&out, base + x * 4LL + 3, 255);
                            gx_put(&out, base + x * 4LL + 2, (unsigned char)(c >= 255 ? 0 : ~c));
                            gx_put(&out, base + x * 4LL + 1, (unsigned char)(m >= 255 ? 0 : ~m));
                            gx_put(&out, base + x * 4LL, (unsigned char)(yy < 255 ? ~yy : 0));
                        }
                    } else if (cinfo.out_color_space == JCS_GRAYSCALE) {
                        for (x = 0; x < width; x++)
                            gx_put(&out, base + x, row[x]);
                    } else {
                        for (x = 0; x < width; x++) {
                            gx_put(&out, base + x * 4LL + 3, 255);
                            gx_put(&out, base + x * 4LL + 2, row[x * 3]);
                            gx_put(&out, base + x * 4LL + 1, row[x * 3 + 1]);
                            gx_put(&out, base + x * 4LL, row[x * 3 + 2]);
                        }
                    }
                } else {
                    for (x = 0; x < width; x++) {
                        gx_put(&out, base + x * 4LL + 3, row[x * 4]);
                        gx_put(&out, base + x * 4LL + 2, row[x * 4 + 1]);
                        gx_put(&out, base + x * 4LL + 1, row[x * 4 + 2]);
                        gx_put(&out, base + x * 4LL, row[x * 4 + 3]);
                    }
                }
                base += stride;
            }
            y++;
        } while (y < (int)cinfo.output_height);
    }
    jpeg_finish_decompress(&cinfo);
    jpeg_destroy_decompress(&cinfo);
    return 1;
}

/* ---- destination manager (the game's jpeg_stdio_dest over a GSTREAM) ---- */

#define OUTPUT_BUF_SIZE 4096

typedef struct {
    struct jpeg_destination_mgr pub;
    gimex_out *outfile;
    JOCTET *buffer;
} gx_destination_mgr;

static void gx_init_destination(j_compress_ptr cinfo)
{
    gx_destination_mgr *dest = (gx_destination_mgr *)cinfo->dest;
    dest->buffer = (JOCTET *)(*cinfo->mem->alloc_small)((j_common_ptr)cinfo, JPOOL_IMAGE, OUTPUT_BUF_SIZE * sizeof(JOCTET));
    dest->pub.next_output_byte = dest->buffer;
    dest->pub.free_in_buffer = OUTPUT_BUF_SIZE;
}

static boolean gx_empty_output_buffer(j_compress_ptr cinfo)
{
    gx_destination_mgr *dest = (gx_destination_mgr *)cinfo->dest;
    if (gimex_out_write(dest->outfile, dest->buffer, OUTPUT_BUF_SIZE) != OUTPUT_BUF_SIZE)
        ERREXIT(cinfo, JERR_FILE_WRITE);
    dest->pub.next_output_byte = dest->buffer;
    dest->pub.free_in_buffer = OUTPUT_BUF_SIZE;
    return TRUE;
}

static void gx_term_destination(j_compress_ptr cinfo)
{
    gx_destination_mgr *dest = (gx_destination_mgr *)cinfo->dest;
    size_t datacount = OUTPUT_BUF_SIZE - dest->pub.free_in_buffer;
    if (datacount > 0) {
        if ((size_t)gimex_out_write(dest->outfile, dest->buffer, (int)datacount) != datacount)
            ERREXIT(cinfo, JERR_FILE_WRITE);
    }
}

static void gx_jpeg_dest(j_compress_ptr cinfo, gimex_out *outfile)
{
    gx_destination_mgr *dest;
    if (cinfo->dest == NULL)
        cinfo->dest = (struct jpeg_destination_mgr *)(*cinfo->mem->alloc_small)((j_common_ptr)cinfo, JPOOL_PERMANENT, sizeof(gx_destination_mgr));
    dest = (gx_destination_mgr *)cinfo->dest;
    dest->pub.init_destination = gx_init_destination;
    dest->pub.empty_output_buffer = gx_empty_output_buffer;
    dest->pub.term_destination = gx_term_destination;
    dest->outfile = outfile;
}

/* JPGwriteline: one row as the scanline libjpeg gets. kind 2 = R, G, B;
 * 0 = A, R, G, B; 1 = gray (the green channel / palette green). */
static void gx_writeline(const unsigned char *pixels, size_t pixels_len, long long at, unsigned char *line, int width, int kind, const unsigned char *ginfo)
{
    int x;
    int bpp32 = gi_get(ginfo, GI_BPP) == 32;
#define SRC(i) gx_get(pixels, pixels_len, at + (i))
#define PAL(i, c) ginfo[GI_PALETTE + SRC(i) * 4 + (c)]
    switch (kind) {
    case 2:
        if (bpp32) {
            for (x = 0; x < width; x++) {
                line[x * 3] = SRC(x * 4LL + 2);
                line[x * 3 + 1] = SRC(x * 4LL + 1);
                line[x * 3 + 2] = SRC(x * 4LL);
            }
            return;
        }
        for (x = 0; x < width; x++) {
            line[x * 3] = PAL(x, 2);
            line[x * 3 + 1] = PAL(x, 1);
            line[x * 3 + 2] = PAL(x, 0);
        }
        return;
    case 0:
        if (bpp32) {
            for (x = 0; x < width; x++) {
                line[x * 4] = SRC(x * 4LL + 3);
                line[x * 4 + 1] = SRC(x * 4LL + 2);
                line[x * 4 + 2] = SRC(x * 4LL + 1);
                line[x * 4 + 3] = SRC(x * 4LL);
            }
            return;
        }
        for (x = 0; x < width; x++) {
            line[x * 4] = PAL(x, 3);
            line[x * 4 + 1] = PAL(x, 2);
            line[x * 4 + 2] = PAL(x, 1);
            line[x * 4 + 3] = PAL(x, 0);
        }
        return;
    case 1:
        if (!bpp32) {
            for (x = 0; x < width; x++)
                line[x] = PAL(x, 1);
            return;
        }
        for (x = 0; x < width; x++)
            line[x] = SRC(x * 4LL + 1);
        return;
    default:
        return;
    }
#undef SRC
#undef PAL
}

/* JPG_write: one baseline JFIF file appended to `out`. */
int gimex_jpg_write(const unsigned char *ginfo, const unsigned char *pixels, size_t pixels_len, int stride, gimex_out *out)
{
    struct jpeg_compress_struct cinfo;
    struct gx_error_mgr jerr;
    unsigned char *volatile line = NULL;
    JSAMPROW rowptr;
    int quality, width, height, comps, kind, i, y, result;
    float dpi;
    unsigned short density;

    quality = gi_get(ginfo, GI_COMPRESSION) == 0 ? 100 : gi_get(ginfo, GI_QUALITY);
    width = gi_get(ginfo, GI_WIDTH);
    height = gi_get(ginfo, GI_HEIGHT);
    if ((gi_get(ginfo, GI_VARIANT) & 1) == 0) {
        if (gi_get(ginfo, GI_BPP) == 8) {
            /* gray when every palette entry below the count has r == g == b
             * (entries past the 256th are GINFO bytes, as in the game) */
            comps = 1;
            kind = 1;
            for (i = 0; i < gi_get(ginfo, GI_PALCOUNT); i++) {
                long e = GI_PALETTE + (long)i * 4;
                if (gi_getb(ginfo, e + 2) != gi_getb(ginfo, e + 1) || gi_getb(ginfo, e + 2) != gi_getb(ginfo, e)) {
                    comps = 3;
                    kind = 2;
                    break;
                }
            }
        } else {
            kind = 2;
            comps = 3;
        }
    } else {
        kind = 0;
        comps = 4;
    }
    cinfo.err = jpeg_std_error(&jerr.pub);
    jerr.pub.error_exit = gx_error_exit;
    jerr.pub.output_message = gx_output_message;
    if (setjmp(jerr.setjmp_buffer) == 0) {
        jpeg_create_compress(&cinfo);
        gx_jpeg_dest(&cinfo, out);
        cinfo.image_width = (JDIMENSION)width;
        cinfo.image_height = (JDIMENSION)height;
        cinfo.input_components = comps;
        cinfo.in_color_space = (J_COLOR_SPACE)kind;
        jpeg_set_defaults(&cinfo);
        jpeg_set_quality(&cinfo, quality, TRUE);
        dpi = gi_getf(ginfo, GI_DPI);
        if (dpi == 0.0f) {
            cinfo.density_unit = 0;
            density = 1;
        } else {
            cinfo.density_unit = 1;
            density = (unsigned short)gx_f2i(dpi);
        }
        cinfo.X_density = density;
        cinfo.Y_density = density;
        jpeg_start_compress(&cinfo, TRUE);
        if ((gi_get(ginfo, GI_VARIANT) & 1) != 0)
            jpeg_write_marker(&cinfo, 0xED, (const JOCTET *)"GIMEXARGB", 9);
        line = (unsigned char *)malloc((size_t)comps * (size_t)width);
        if (line == NULL) {
            result = 0;
        } else {
            if ((int)cinfo.image_height > 0) {
                y = 0;
                do {
                    gx_writeline(pixels, pixels_len, (long long)y * stride, line, width, kind, ginfo);
                    rowptr = line;
                    jpeg_write_scanlines(&cinfo, &rowptr, 1);
                    y++;
                } while (y < (int)cinfo.image_height);
            }
            jpeg_finish_compress(&cinfo);
            result = 1;
        }
    } else {
        result = 0;
    }
    free(line);
    jpeg_destroy_compress(&cinfo);
    return result;
}
