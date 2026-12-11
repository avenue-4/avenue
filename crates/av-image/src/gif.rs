//! Reader for GIF files. It walks the file itself, on top of a bundled copy of an old giflib decoder.
//! Output is 8bpp at the logical screen size, filled first with the transparent index (or the background index).
//! Frame k is built by drawing the earlier frames with disposal 1, erasing those with disposal 2 and skipping the others; frames are shifted (not clipped) to fit the screen; transparent pixels are not stored.
//! The palette is the global one (gray ramp without it), alpha 0 at the last transparent index seen in the whole file; GCE state is sticky.
//! A file needs its trailer to have any frames.
//! 16-bit fields are signed.
//! Interlaced frames: the pass wrap compares the absolute row with the frame height and restarts at row `jump / 2` whatever the frame's top, and a pass that starts past the frame still takes one row of data, so interlaced frames shorter than 5 rows or with a non-zero top come out wrong.
//! The LZW tables keep their quirks: the last prefix entry is never reset by a clear code, and suffix bytes past code 4095 overlap the prefix table when a stream never sends a clear code.
//! Memory that is never initialised reads as zero; writes outside the pixel buffer or the decoder state are dropped.

use crate::info::{GINFO_BYTES, GINFO_SIZE, GimexImage, GimexInfo};
use crate::stream::{GStream, StreamKind};
use framework::cast::*;

/// `GIF_is`: "GIF87a"/"GIF89a".
pub fn is(bytes: &[u8]) -> i32 {
    let mut s = GStream::new(bytes, StreamKind::File);
    let mut sig = [0u8; 6];
    if s.read(&mut sig, 6) == 0 {
        return 0;
    }
    if &sig == b"GIF87a" || &sig == b"GIF89a" { 100 } else { 0 }
}

const NO_SUCH_CODE: i32 = 4098;

// Layout of the decoder state block (`GifFilePrivateType`, 24952 bytes).
const MASKS: usize = 0x40;
const BUF: usize = 0x74;
const STACK: usize = 0x174;
const SUFFIX: usize = 0x1173;
const PREFIX: usize = 0x2174;
const PRIVATE_SIZE: usize = 24952;

/// The destination of a read: writes outside it are dropped.
struct Pixels<'a> {
    bits: &'a mut [u8],
}

impl Pixels<'_> {
    fn put(&mut self, at: i64, v: u8) {
        if let Some(slot) = usize::try_from(at).ok().and_then(|i| self.bits.get_mut(i)) {
            *slot = v;
        }
    }

    fn fill(&mut self, at: i64, v: u8, count: i64) {
        for i in 0..count.max(0) {
            self.put(at + i, v);
        }
    }
}

/// `GifFileType` plus its private decoder state.
struct GifFile<'a, 's> {
    s: &'s mut GStream<'a>,
    swidth: i32,
    sheight: i32,
    sbits: i32,
    background: i32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    interlace: i32,
    /// f2c: transparent index, -1 until a GCE gives one.
    transparent: i32,
    /// f30: GCE delay.
    delay: i32,
    /// f34: GCE packed byte & 0x1C.
    disposal: i32,
    global: Option<Vec<u8>>,
    images: i32,
    // private
    code_size: i32,
    clear_code: i32,
    eof_code: i32,
    running_code: i32,
    running_bits: i32,
    max_code1: i32,
    last_code: i32,
    stack_ptr: i32,
    shift_state: i32,
    shift_dword: u32,
    pixel_count: i32,
    /// The state block as bytes, so that the tables overlap as they do in the
    /// original: code masks, block buffer, stack, suffix and prefix tables.
    state: Vec<u8>,
}

impl GifFile<'_, '_> {
    fn byte(&self, at: usize) -> u8 {
        self.state.get(at).copied().unwrap_or(0)
    }

    fn set_byte(&mut self, at: usize, v: u8) {
        if let Some(slot) = self.state.get_mut(at) {
            *slot = v;
        }
    }

    fn dword(&self, at: usize) -> u32 {
        u32::from_le_bytes([self.byte(at), self.byte(at + 1), self.byte(at + 2), self.byte(at + 3)])
    }

    fn prefix(&self, code: i32) -> i32 {
        match usize::try_from(code) {
            Ok(c) => self.dword(PREFIX.saturating_add(c.saturating_mul(4))).cast_signed(),
            Err(_) => 0,
        }
    }

    fn set_prefix(&mut self, code: i32, v: i32) {
        if let Ok(c) = usize::try_from(code) {
            let at = PREFIX.saturating_add(c.saturating_mul(4));
            for (i, b) in v.to_le_bytes().into_iter().enumerate() {
                self.set_byte(at.saturating_add(i), b);
            }
        }
    }

    /// `memset_pattern16(Prefix, NO_SUCH_CODE, 16380)`: 4095 entries, the last
    /// one keeps what it had.
    fn reset_prefix(&mut self) {
        for code in 0..4095 {
            self.set_prefix(code, NO_SUCH_CODE);
        }
    }

    /// Reads `count` bytes into the block buffer at `Buf[1..]`.
    fn read_block(&mut self, count: u8) -> i32 {
        let mut tmp = [0u8; 255];
        let n = self.s.read(&mut tmp, i32::from(count));
        self.state[BUF + 1..BUF + 1 + n.wrap::<usize>()].copy_from_slice(&tmp[..n.wrap::<usize>()]);
        n
    }

    /// `DGifGetExtensionNext`: Ok(true) when a block was read into the buffer,
    /// Ok(false) for the terminator, Err for a failed read.
    fn extension_next(&mut self) -> Result<bool, ()> {
        let Some(count) = self.s.byte() else { return Err(()) };
        if count == 0 {
            return Ok(false);
        }
        self.state[BUF] = count;
        if self.read_block(count) == 0 {
            return Err(());
        }
        Ok(true)
    }

    /// `GIFSkipImage`: steps over the data sub-blocks by seeking.
    fn skip_image(&mut self) -> bool {
        loop {
            let Some(count) = self.s.byte() else { return false };
            if !self.s.seek(self.s.tell().wrapping_add(u32::from(count))) {
                return false;
            }
            if count == 0 {
                return true;
            }
        }
    }

    /// `LoadImage`: decodes the current image into the canvas.
    fn load_image(&mut self, out: &mut Pixels, stride: i32) -> bool {
        let left = self.left.max(0);
        let top = self.top.max(0);
        let y0 =
            if self.height.wrapping_add(top) <= self.sheight { top } else { self.sheight.wrapping_sub(self.height) };
        let x0 = if left.wrapping_add(self.width) <= self.swidth { left } else { self.swidth.wrapping_sub(self.width) };
        if (y0 | x0) < 0 {
            return false;
        }
        if self.height <= 0 {
            return true;
        }
        let mut row = y0;
        let mut jump = 8i32;
        let mut done = 0i32;
        loop {
            let width = self.width;
            let line_at = i64::from(row.wrapping_mul(stride)) + i64::from(x0);
            self.pixel_count = self.pixel_count.wrapping_sub(width);
            if !self.decode_line(out, line_at, width) {
                return false;
            }
            if self.pixel_count == 0 {
                // flush the rest of the image data
                let Some(mut count) = self.s.byte() else { return false };
                loop {
                    if count == 0 {
                        self.state[BUF] = 0;
                        self.pixel_count = 0;
                        break;
                    }
                    self.state[BUF] = count;
                    if self.read_block(count) == 0 {
                        return false;
                    }
                    let Some(c) = self.s.byte() else { return false };
                    count = c;
                }
            }
            if self.interlace == 0 {
                row = row.wrapping_add(1);
            } else {
                row = row.wrapping_add(jump);
                if row >= self.height {
                    if row & (jump - 1) != 0 {
                        jump >>= 1;
                    }
                    row = jump >> 1;
                }
            }
            done += 1;
            if done >= self.height {
                return true;
            }
        }
    }

    /// One line of `width` pixels (giflib's `DGifDecompressLine`, as the
    /// original has it). False where the original gives up.
    fn decode_line(&mut self, out: &mut Pixels, line_at: i64, width: i32) -> bool {
        let clear = self.clear_code;
        let eof = self.eof_code;
        let mut last_code = self.last_code;
        let mut sp = self.stack_ptr;
        let mut i = 0i32;
        if sp != 0 && width > 0 {
            // pixels left on the stack by the previous line
            loop {
                let pix = self.byte((STACK.wrap::<i64>() + i64::from(sp) - 1 - i64::from(i)).wrap::<usize>());
                if self.transparent != i32::from(pix) {
                    out.put(line_at + i64::from(i), pix);
                }
                i += 1;
                if sp == i || i >= width {
                    break;
                }
            }
            sp -= i;
        }
        while i < width {
            // DGifDecompressInput
            while self.shift_state < self.running_bits {
                let next;
                if self.state[BUF] != 0 {
                    let idx = self.state[BUF + 1];
                    self.state[BUF + 1] = idx.wrapping_add(1);
                    next = self.state[BUF + idx as usize];
                } else {
                    let Some(count) = self.s.byte() else { return false };
                    self.state[BUF] = count;
                    if self.read_block(count) == 0 {
                        return false;
                    }
                    next = self.state[BUF + 1];
                    self.state[BUF + 1] = 2;
                }
                self.state[BUF] = self.state[BUF].wrapping_sub(1);
                self.shift_dword |= u32::from(next).wrapping_shl(self.shift_state.cast_unsigned());
                self.shift_state += 8;
            }
            let bits = self.running_bits;
            let mask = self.dword((MASKS.wrap::<i64>() + 4 * i64::from(bits)).wrap::<usize>());
            let code = (mask & self.shift_dword).cast_signed();
            self.shift_dword = self.shift_dword.wrapping_shr(bits.cast_unsigned());
            self.shift_state -= bits;
            let old_running = self.running_code;
            self.running_code = old_running.wrapping_add(1);
            if bits <= 11 && old_running >= self.max_code1 {
                self.max_code1 = self.max_code1.wrapping_add(self.max_code1);
                self.running_bits = bits + 1;
            }
            if code == eof {
                // the line ends here, whatever is still missing
                break;
            }
            if code == clear {
                self.reset_prefix();
                self.running_code = self.eof_code.wrapping_add(1);
                self.running_bits = self.code_size.wrapping_add(1);
                self.max_code1 = 1i32.wrapping_shl(self.running_bits.cast_unsigned());
                self.last_code = NO_SUCH_CODE;
                last_code = NO_SUCH_CODE;
                continue;
            }
            if code < clear {
                // a single pixel
                if code != self.transparent {
                    out.put(line_at + i64::from(i), code.trunc::<u8>());
                }
                i += 1;
            } else {
                let mut prefix;
                if self.prefix(code) == NO_SUCH_CODE {
                    // only the code about to be defined may be used early
                    if code != old_running.wrapping_sub(1) {
                        return false;
                    }
                    let first = self.prefix_char(last_code, clear);
                    self.set_byte((STACK.wrap::<i64>() + i64::from(sp)).wrap::<usize>(), first);
                    sp += 1;
                    self.set_byte((SUFFIX.wrap::<i64>() + i64::from(self.running_code) - 2).wrap::<usize>(), first);
                    prefix = last_code;
                } else {
                    prefix = code;
                }
                // push the string, last pixel first
                let base = sp;
                let mut j = 0i32;
                while prefix > clear && prefix <= 0xFFF {
                    let c = self.byte((SUFFIX.wrap::<i64>() + i64::from(prefix)).wrap::<usize>());
                    self.set_byte((STACK.wrap::<i64>() + i64::from(base) + i64::from(j)).wrap::<usize>(), c);
                    prefix = self.prefix(prefix);
                    j += 1;
                    if j >= 0x1000 {
                        return false;
                    }
                }
                if j > 0xFFD || prefix > 0xFFF {
                    return false;
                }
                self.set_byte(
                    (STACK.wrap::<i64>() + i64::from(base) + i64::from(j)).wrap::<usize>(),
                    prefix.trunc::<u8>(),
                );
                sp = base + 1 + j;
                // pop to the line
                while i < width && sp != 0 {
                    let pix = self.byte((STACK.wrap::<i64>() + i64::from(sp) - 1).wrap::<usize>());
                    if self.transparent != i32::from(pix) {
                        out.put(line_at + i64::from(i), pix);
                    }
                    sp -= 1;
                    i += 1;
                }
            }
            if last_code != NO_SUCH_CODE {
                let slot = self.running_code.wrapping_sub(2);
                self.set_prefix(slot, last_code);
                let from = if code == slot { last_code } else { code };
                let c = self.prefix_char(from, clear);
                self.set_byte((SUFFIX.wrap::<i64>() + i64::from(slot)).wrap::<usize>(), c);
            }
            last_code = code;
        }
        self.last_code = last_code;
        self.stack_ptr = sp;
        true
    }

    /// `DGifGetPrefixChar`: follows the prefix chain down to a root code (4095
    /// steps at most) and returns its low byte.
    fn prefix_char(&self, mut code: i32, clear: i32) -> u8 {
        let mut steps = 0u32;
        while code > clear {
            code = self.prefix(code);
            if steps > 0xFFE {
                break;
            }
            steps += 1;
        }
        code.trunc::<u8>()
    }
}

/// What a walk produced.
struct Walk {
    swidth: i32,
    sheight: i32,
    sbits: i32,
    interlace: i32,
    transparent: i32,
    delay: i32,
    global: Option<Vec<u8>>,
    images: i32,
}

/// `GIFgetinfo(stream, frame, pixels, stride)`: the walk over the file. Without
/// a destination it steps over every image and needs the trailer; with one it
/// composes frames up to `frame` and stops there.
fn get_info(s: &mut GStream, frame: i32, mut dst: Option<(&mut [u8], i32)>) -> Option<Walk> {
    s.seek(0);
    let mut sig = [0u8; 6];
    if s.read(&mut sig, 6) == 0 {
        return None;
    }
    if &sig != b"GIF87a" && &sig != b"GIF89a" {
        return None;
    }
    let mut state = vec![0u8; PRIVATE_SIZE];
    for bits in 0..13usize {
        let mask = (1u32 << bits) - 1;
        state[MASKS + bits * 4..MASKS + bits * 4 + 4].copy_from_slice(&mask.to_le_bytes());
    }
    let mut g = GifFile {
        s,
        swidth: 0,
        sheight: 0,
        sbits: 0,
        background: 0,
        left: 0,
        top: 0,
        width: 0,
        height: 0,
        interlace: 0,
        transparent: -1,
        delay: 0,
        disposal: 0,
        global: None,
        images: 0,
        code_size: 0,
        clear_code: 0,
        eof_code: 0,
        running_code: 0,
        running_bits: 0,
        max_code1: 0,
        last_code: 0,
        stack_ptr: 0,
        shift_state: 0,
        shift_dword: 0,
        pixel_count: 0,
        state,
    };
    // A 2-byte field, signed. The buffer keeps its bytes when a read fails
    // (it is where the code size byte is read later).
    let mut word = [0u8; 2];
    let read_word = |g: &mut GifFile, word: &mut [u8; 2]| -> Option<i32> {
        (g.s.read(word, 2) != 0).then(|| i32::from(i16::from_le_bytes(*word)))
    };
    g.swidth = read_word(&mut g, &mut word)?;
    g.sheight = read_word(&mut g, &mut word)?;
    let mut three = [0u8; 3];
    if g.s.read(&mut three, 3) == 0 {
        return None;
    }
    let flags = three[0];
    g.sbits = i32::from(flags & 7) + 1;
    g.background = i32::from(three[1]);
    if flags & 0x80 != 0 {
        let count = 1usize << g.sbits;
        let mut map = vec![0u8; count * 3];
        for i in 0..count {
            if g.s.read(&mut three, 3) == 0 {
                return None;
            }
            map[i * 3..i * 3 + 3].copy_from_slice(&three);
        }
        g.global = Some(map);
    }
    let mut index = -1i32;
    // The extension label and block of the last extension read (the original
    // keeps using them when a read fails).
    let mut label = 0u8;
    let mut have_block = false;
    loop {
        let kind = g.s.byte()?;
        match kind {
            0x2C => {
                let mut ok = true;
                'descriptor: {
                    let mut fields = [0i32; 4];
                    for f in &mut fields {
                        if let Some(v) = read_word(&mut g, &mut word) {
                            *f = v;
                        } else {
                            ok = false;
                            break 'descriptor;
                        }
                        // each field is stored as soon as it is read
                    }
                    [g.left, g.top, g.width, g.height] = fields;
                    let Some(flags) = g.s.byte() else {
                        ok = false;
                        break 'descriptor;
                    };
                    g.interlace = i32::from(flags & 0x40);
                    if flags & 0x80 != 0 {
                        // the local color map is read and never used
                        let count = 1usize << ((flags & 7) + 1);
                        for _ in 0..count {
                            if g.s.read(&mut three, 3) == 0 {
                                ok = false;
                                break 'descriptor;
                            }
                        }
                    }
                    // DGifSetupDecompress
                    g.pixel_count = g.height.wrapping_mul(g.width);
                    let mut size = [word[0]];
                    g.s.read(&mut size, 1);
                    word[0] = size[0];
                    let size = i32::from(size[0]);
                    g.state[BUF] = 0;
                    g.code_size = size;
                    g.clear_code = 1i32.wrapping_shl(size.cast_unsigned());
                    g.eof_code = g.clear_code.wrapping_add(1);
                    g.running_code = g.clear_code.wrapping_add(2);
                    g.running_bits = size + 1;
                    g.max_code1 = 2i32.wrapping_shl(size.cast_unsigned());
                    g.stack_ptr = 0;
                    g.shift_state = 0;
                    g.last_code = NO_SUCH_CODE;
                    g.shift_dword = 0;
                    g.reset_prefix();
                }
                if !ok {
                    // The original goes on to count the image and work on it
                    // before giving up; the walk has failed either way.
                    return None;
                }
                index += 1;
                match dst.as_mut() {
                    None => {
                        if !g.skip_image() {
                            return None;
                        }
                    }
                    Some((bits, stride)) => {
                        let stride = *stride;
                        let mut out = Pixels { bits };
                        let fill = (if g.transparent >= 0 { g.transparent } else { g.background }).trunc::<u8>();
                        if index == 0 {
                            for y in 0..i64::from(g.sheight.max(0)) {
                                out.fill(y * i64::from(stride), fill, i64::from(g.swidth));
                            }
                        }
                        let ok = if index < frame {
                            match (g.disposal.cast_unsigned()).rotate_right(2) {
                                1 => g.load_image(&mut out, stride),
                                method => {
                                    if method == 2 && g.height > 0 {
                                        let mut y = i64::from(g.top);
                                        loop {
                                            if y >= 0 && y < i64::from(g.sheight) {
                                                let x = g.left.max(0);
                                                let w = g.left.min(0).wrapping_add(g.width);
                                                let over = g.swidth.wrapping_sub(w.wrapping_add(x)).min(0);
                                                out.fill(
                                                    y * i64::from(stride) + i64::from(x),
                                                    fill,
                                                    i64::from(over.wrapping_add(w)),
                                                );
                                            }
                                            y += 1;
                                            if y >= i64::from(g.height) + i64::from(g.top) {
                                                break;
                                            }
                                        }
                                    }
                                    g.skip_image()
                                }
                            }
                        } else {
                            g.load_image(&mut out, stride)
                        };
                        if !ok {
                            return None;
                        }
                    }
                }
            }
            0x21 => {
                let mut ok = true;
                match g.s.byte() {
                    None => ok = false,
                    Some(l) => {
                        label = l;
                        match g.extension_next() {
                            Ok(block) => have_block = block,
                            Err(()) => ok = false,
                        }
                    }
                }
                if label == 0xF9 {
                    if !have_block {
                        // a graphic control extension without data: the
                        // original reads through a null pointer here
                        return None;
                    }
                    let packed = g.state[BUF + 1];
                    g.disposal = i32::from(packed & 0x1C);
                    g.delay = i32::from(u16::from_le_bytes([g.state[BUF + 2], g.state[BUF + 3]]));
                    if packed & 1 != 0 {
                        g.transparent = i32::from(g.state[BUF + 4]);
                    }
                }
                while have_block {
                    if let Ok(block) = g.extension_next() {
                        have_block = block;
                    } else {
                        // The original retries the failed read forever
                        // here (a file cut inside an extension hangs it).
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    return None;
                }
            }
            // The trailer ends the walk; reading a frame the file does not
            // have "succeeds" with what was composed so far.
            0x3B => break,
            _ => return None,
        }
        if dst.is_some() && index >= frame {
            break;
        }
    }
    if dst.is_none() {
        g.images = index + 1;
    }
    Some(Walk {
        swidth: g.swidth,
        sheight: g.sheight,
        sbits: g.sbits,
        interlace: g.interlace,
        transparent: g.transparent,
        delay: g.delay,
        global: g.global,
        images: g.images,
    })
}

/// `GIF_open`: the number of images (0 on any structural error, including a
/// missing trailer).
pub fn frame_count(s: &mut GStream) -> i32 {
    get_info(s, 0, None).map_or(0, |w| w.images)
}

/// `GIF_info`. `count` is what `GIF_open` returned.
pub fn read_info(s: &mut GStream, frame: i32, count: i32) -> Option<GimexInfo> {
    let w = get_info(s, frame, None)?;
    if count <= frame {
        return None;
    }
    let bits = if w.sbits != 0 { w.sbits } else { 8 };
    let colors = 1i32.wrapping_shl(bits.cast_unsigned()).min(256);
    let mut g = vec![0u8; GINFO_BYTES];
    let put = |g: &mut [u8], at: usize, v: i32| g[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut g, 0x4, GINFO_SIZE.cast_signed());
    put(&mut g, 0xc, frame);
    put(&mut g, 0x10, w.swidth);
    put(&mut g, 0x14, w.sheight);
    put(&mut g, 0x428, i32::from(w.interlace != 0));
    put(&mut g, 0x42c, 1);
    put(&mut g, 0x430, 100);
    put(&mut g, 0x438, i32::from(w.transparent >= 0));
    put(&mut g, 0x43c, 8);
    put(&mut g, 0x440, 8);
    put(&mut g, 0x444, 8);
    put(&mut g, 0x18, 8);
    put(&mut g, 0x1c, bits);
    put(&mut g, 0x24, colors);
    let rate = if w.delay == 0 { 15.0f32 } else { 100.0f32 / w.delay.to_f32_lossy() };
    put(&mut g, 0x2a60, rate.to_bits().cast_signed());
    let alpha = |i: usize| if w.transparent.cast_unsigned() as usize == i { 0 } else { 255 };
    match &w.global {
        None => {
            for i in 0..256usize {
                g[0x28 + i * 4..0x28 + i * 4 + 4].copy_from_slice(&[
                    i.trunc::<u8>(),
                    i.trunc::<u8>(),
                    i.trunc::<u8>(),
                    alpha(i),
                ]);
            }
        }
        Some(map) => {
            for i in 0..colors.wrap::<usize>() {
                g[0x28 + i * 4..0x28 + i * 4 + 4].copy_from_slice(&[
                    map[i * 3 + 2],
                    map[i * 3 + 1],
                    map[i * 3],
                    alpha(i),
                ]);
            }
        }
    }
    Some(GimexInfo::from_raw(&g))
}

/// `GIF_read`: composes frame `info.frame` into `dst` (8bpp, `stride` per row).
pub fn read_pixels(s: &mut GStream, info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    get_info(s, info.frame, Some((dst, stride))).is_some()
}

pub fn decode(bytes: &[u8], frame: i32) -> Option<GimexImage> {
    let mut s = GStream::new(bytes, StreamKind::File);
    let count = frame_count(&mut s);
    let info = read_info(&mut s, frame, count)?;
    let mut pixels = vec![0u8; info.frame_bytes()?];
    let stride = info.row_bytes().trunc::<i32>();
    read_pixels(&mut s, &info, &mut pixels, stride).then_some(GimexImage { info, pixels })
}

/// Writes `bytes` at `pos` (overwriting or extending), as the image layer's seekable
/// GSTREAM does.
fn put(out: &mut Vec<u8>, pos: &mut usize, bytes: &[u8]) {
    let end = *pos + bytes.len();
    if out.len() < *pos {
        out.resize(*pos, 0);
    }
    if out.len() < end {
        out.resize(end, 0);
    }
    out[*pos..end].copy_from_slice(bytes);
    *pos = end;
}

const FLUSH_OUTPUT: u32 = 0x1000;
const FIRST_CODE: u32 = 0x1001;
const LZ_MAX_CODE: u32 = 0xFFF;

/// The GIF writer, built on a bundled copy of giflib's encoder.
/// `open` writes "`GIF87a`"; the first frame writes the logical screen (size of that frame, color resolution and bits per pixel = `source_bpp`, background = transparent index or 0, `1 << source_bpp` palette entries, no sort, aspect 0) followed by a NETSCAPE2.0 loop block (loop count 0);
/// the transparent index is the first palette entry with alpha <= 63 when the first frame has alpha bits; every frame then maps pixels whose palette alpha is <= 63 to it;
/// each frame gets a graphic control extension (disposal 2, transparency when there is a transparent index, delay `100 / frame_rate + 0.5` clamped to 0..6000, or 10 without a frame rate) unless it has neither a frame rate nor a transparent index; then an image descriptor at (`origin[0]`, `origin[1]`) without a local palette and the LZW data (code size max(bpp, 2), clear at 4095 codes, 255-byte sub-blocks);
/// a frame larger than the screen rewrites the screen size;
/// frames deeper than 8 bits fail without writing anything; `close` writes the trailer.
pub struct GifWriter {
    pos: usize,
    next: usize,
    screen_pos: usize,
    max_w: i32,
    max_h: i32,
    frame: i32,
    trans: i32,
    flags: u32,
    global_map: bool,
    bits_per_pixel: i32,
    pixel_count: i32,
    image_width: i32,
    lzw: Lzw,
}

#[derive(Default)]
struct Lzw {
    mask_bits: i32,
    clear_code: u32,
    eof_code: u32,
    running_code: u32,
    running_bits: u32,
    max_code1: u32,
    crnt_code: u32,
    shift_state: i32,
    shift_dword: u32,
    block: Vec<u8>,
    table: framework::collections::HashMap<u32, u32>,
}

impl GifWriter {
    /// `GIF_wopen` (`EGifOpenFileHandle` writes the signature).
    pub fn open(out: &mut Vec<u8>) -> GifWriter {
        let mut pos = 0;
        put(out, &mut pos, b"GIF87a");
        GifWriter {
            pos,
            next: pos,
            screen_pos: pos,
            max_w: 0,
            max_h: 0,
            frame: -1,
            trans: -1,
            flags: 1,
            global_map: false,
            bits_per_pixel: 0,
            pixel_count: 0,
            image_width: 0,
            lzw: Lzw::default(),
        }
    }

    /// `GIF_write`: one 8bpp frame.
    pub fn write(&mut self, out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> bool {
        if info.bpp > 8 {
            return false;
        }
        let pal = |i: usize| info.palette.get(i).copied().unwrap_or(0).to_le_bytes();
        let mut ok;
        if self.frame == -1 {
            self.trans = -1;
            self.pos = self.next;
            let mut colors = [0u8; 768];
            let mut i = 0;
            while (i.trunc::<i32>()) < info.palette_count {
                let [b, g, r, a] = pal(i);
                if i < 256 {
                    colors[i * 3..i * 3 + 3].copy_from_slice(&[r, g, b]);
                }
                if info.alpha_bits != 0 && a <= 63 && self.trans < 0 {
                    self.trans = i.trunc::<i32>();
                }
                i += 1;
            }
            ok = self.put_screen_desc(
                out,
                info.width,
                info.height,
                info.source_bpp,
                self.trans.max(0),
                info.source_bpp,
                &colors,
            );
            self.max_h = info.height;
            self.max_w = info.width;
            self.next = self.pos;
        } else {
            ok = true;
        }
        self.pos = self.next;
        let gce_delay = if info.frame_rate != 0.0 {
            let v = (100.0f32 / info.frame_rate + 0.5).trunc_sat::<i32>();
            Some(if v > 0 { v.min(6000).trunc::<u16>() } else { 0 })
        } else if self.trans >= 0 {
            Some(10)
        } else {
            None
        };
        if let Some(delay) = gce_delay {
            let flags = if self.trans < 0 { 8u8 } else { 9 };
            let d = delay.to_le_bytes();
            let ext = [flags, d[0], d[1], self.trans.trunc::<u8>()];
            if !self.put_extension(out, 0xF9, &ext) {
                ok = false;
            }
        }
        if info.width > self.max_w || info.height > self.max_h {
            let here = self.pos;
            self.pos = self.screen_pos;
            put(out, &mut self.pos, &(info.width.trunc::<u16>()).to_le_bytes());
            put(out, &mut self.pos, &(info.height.trunc::<u16>()).to_le_bytes());
            self.pos = here;
            self.max_w = info.width;
            self.max_h = info.height;
        }
        if !self.put_image_desc(out, info.origin[0], info.origin[1], info.width, info.height, info.source_bpp) {
            ok = false;
        }
        if ok && info.height > 0 {
            let w = info.width.max(0).wrap::<usize>();
            for y in 0..info.height.wrap::<usize>() {
                let row_at = y.cast_signed() * stride as isize;
                let mut line: Vec<u8> = (0..w)
                    .map(|x| {
                        let idx = usize::try_from(row_at + x.cast_signed())
                            .ok()
                            .and_then(|i| pixels.get(i))
                            .copied()
                            .unwrap_or(0);
                        if pal(idx as usize)[3] <= 63 && self.trans >= 0 { self.trans.trunc::<u8>() } else { idx }
                    })
                    .collect();
                if !self.put_line(out, &mut line) {
                    ok = false;
                    break;
                }
            }
        }
        self.next = self.pos;
        self.frame += 1;
        ok
    }

    /// `GIF_wclose` (`EGifCloseFile` writes the trailer).
    pub fn close(mut self, out: &mut Vec<u8>) {
        if self.flags & 1 != 0 {
            put(out, &mut self.pos, b";");
        }
    }

    /// `EGifPutScreenDesc` (+ `GifPutNetscapeBlock`).
    fn put_screen_desc(
        &mut self,
        out: &mut Vec<u8>,
        w: i32,
        h: i32,
        color_res: i32,
        bg: i32,
        bpp: i32,
        colors: &[u8; 768],
    ) -> bool {
        if self.flags & 3 != 1 {
            return false;
        }
        self.bits_per_pixel = bpp;
        self.global_map = true;
        put(out, &mut self.pos, &(w.trunc::<u16>()).to_le_bytes());
        put(out, &mut self.pos, &(h.trunc::<u16>()).to_le_bytes());
        let packed = 0x80u32
            | (color_res.cast_unsigned()).wrapping_shl(4).wrapping_add(0xF0)
            | (bpp.cast_unsigned()).wrapping_add(0xFF);
        put(out, &mut self.pos, &[packed.trunc::<u8>(), bg.trunc::<u8>(), 0]);
        if bpp != 31 {
            let n = 1usize.checked_shl(bpp.cast_unsigned()).unwrap_or(0);
            for i in 0..n {
                let c = colors.get(i * 3..i * 3 + 3).unwrap_or(&[0, 0, 0]);
                put(out, &mut self.pos, c);
            }
        }
        put(out, &mut self.pos, &[0x21, 0xFF, 0x0B]);
        put(out, &mut self.pos, b"NETSCAPE2.0");
        put(out, &mut self.pos, &[3, 1, 0, 0, 0]);
        self.flags |= 2;
        true
    }

    /// `EGifPutExtension`: one sub-block.
    fn put_extension(&mut self, out: &mut Vec<u8>, code: u8, payload: &[u8]) -> bool {
        if self.flags & 1 == 0 {
            return false;
        }
        put(out, &mut self.pos, &[0x21, code, payload.len().trunc::<u8>()]);
        put(out, &mut self.pos, payload);
        put(out, &mut self.pos, &[0]);
        true
    }

    /// `EGifPutImageDesc` without a local palette, then the LZW setup.
    fn put_image_desc(&mut self, out: &mut Vec<u8>, left: i32, top: i32, w: i32, h: i32, bpp: i32) -> bool {
        if self.flags & 4 != 0 {
            if self.flags & 1 == 0 || self.pixel_count > 0 {
                return false;
            }
        } else if self.flags & 1 == 0 {
            return false;
        }
        self.image_width = w;
        put(out, &mut self.pos, &[0x2C]);
        for v in [left, top, w, h] {
            put(out, &mut self.pos, &(v.trunc::<u16>()).to_le_bytes());
        }
        put(out, &mut self.pos, &[(bpp.cast_unsigned()).wrapping_add(0xFF).trunc::<u8>()]);
        if !self.global_map {
            return false;
        }
        self.flags |= 4;
        self.pixel_count = h.wrapping_mul(w);
        let code_size = if self.bits_per_pixel <= 1 { 2 } else { self.bits_per_pixel };
        put(out, &mut self.pos, &[code_size.trunc::<u8>()]);
        let cs = code_size.cast_unsigned();
        self.lzw = Lzw {
            mask_bits: code_size,
            clear_code: 1u32.wrapping_shl(cs),
            eof_code: 1u32.wrapping_shl(cs) + 1,
            running_code: 1u32.wrapping_shl(cs) + 2,
            running_bits: cs + 1,
            max_code1: 2u32.wrapping_shl(cs),
            crnt_code: FIRST_CODE,
            shift_state: 0,
            shift_dword: 0,
            block: vec![0],
            table: std::collections::HashMap::default(),
        };
        let clear = self.lzw.clear_code;
        self.compress_output(out, clear);
        true
    }

    /// `EGifPutLine` + `EGifCompressLine`.
    fn put_line(&mut self, out: &mut Vec<u8>, line: &mut [u8]) -> bool {
        if self.flags & 1 == 0 {
            return false;
        }
        let len = if line.is_empty() { self.image_width.max(0).wrap::<usize>() } else { line.len() };
        self.pixel_count -= len.trunc::<i32>();
        if self.pixel_count < 0 {
            return false;
        }
        let mask =
            [0u8, 1, 3, 7, 15, 31, 63, 127, 255].get(self.lzw.mask_bits.wrap::<usize>()).copied().unwrap_or(0xFF);
        for p in line.iter_mut() {
            *p &= mask;
        }
        let mut i = 0;
        let mut code = self.lzw.crnt_code;
        if code == FIRST_CODE {
            code = u32::from(line.first().copied().unwrap_or(0));
            i = 1;
        }
        while i < len {
            let pixel = u32::from(line.get(i).copied().unwrap_or(0));
            i += 1;
            let key = (code << 8) | pixel;
            if let Some(&c) = self.lzw.table.get(&key) {
                code = c;
            } else {
                self.compress_output(out, code);
                code = pixel;
                if self.lzw.running_code >= LZ_MAX_CODE {
                    let clear = self.lzw.clear_code;
                    self.compress_output(out, clear);
                    self.lzw.running_code = self.lzw.eof_code + 1;
                    self.lzw.running_bits = self.lzw.mask_bits.cast_unsigned() + 1;
                    self.lzw.max_code1 = 1u32 << self.lzw.running_bits;
                    self.lzw.table.clear();
                } else {
                    let rc = self.lzw.running_code;
                    self.lzw.running_code += 1;
                    self.lzw.table.insert(key, rc);
                }
            }
        }
        self.lzw.crnt_code = code;
        if self.pixel_count == 0 {
            self.compress_output(out, code);
            let eof = self.lzw.eof_code;
            self.compress_output(out, eof);
            self.compress_output(out, FLUSH_OUTPUT);
        }
        true
    }

    /// `EGifCompressOutput`.
    fn compress_output(&mut self, out: &mut Vec<u8>, code: u32) {
        if code == FLUSH_OUTPUT {
            while self.lzw.shift_state > 0 {
                let b = self.lzw.shift_dword.trunc::<u8>();
                self.buffered_output(out, Some(b));
                self.lzw.shift_dword >>= 8;
                self.lzw.shift_state -= 8;
            }
            self.lzw.shift_state = 0;
            self.buffered_output(out, None);
        } else {
            self.lzw.shift_dword |= code.wrapping_shl(self.lzw.shift_state.cast_unsigned());
            self.lzw.shift_state += self.lzw.running_bits.cast_signed();
            while self.lzw.shift_state >= 8 {
                let b = self.lzw.shift_dword.trunc::<u8>();
                self.buffered_output(out, Some(b));
                self.lzw.shift_dword >>= 8;
                self.lzw.shift_state -= 8;
            }
        }
        if code <= LZ_MAX_CODE && self.lzw.running_code >= self.lzw.max_code1 {
            self.lzw.running_bits += 1;
            self.lzw.max_code1 = 1u32.wrapping_shl(self.lzw.running_bits);
        }
    }

    /// `EGifBufferedOutput`: 255-byte sub-blocks; `None` flushes and writes the
    /// block terminator.
    fn buffered_output(&mut self, out: &mut Vec<u8>, byte: Option<u8>) {
        let n = self.lzw.block[0];
        match byte {
            None => {
                if n != 0 {
                    let block = self.lzw.block[..=(n as usize)].to_vec();
                    put(out, &mut self.pos, &block);
                }
                self.lzw.block[0] = 0;
                put(out, &mut self.pos, &[0]);
            }
            Some(b) => {
                if n == 255 {
                    let block = self.lzw.block[..256].to_vec();
                    put(out, &mut self.pos, &block);
                    self.lzw.block[0] = 0;
                }
                let n = self.lzw.block[0] as usize + 1;
                self.lzw.block.resize(n.max(self.lzw.block.len()), 0);
                if self.lzw.block.len() <= n {
                    self.lzw.block.resize(n + 1, 0);
                }
                self.lzw.block[0] = n.trunc::<u8>();
                self.lzw.block[n] = b;
            }
        }
    }
}
