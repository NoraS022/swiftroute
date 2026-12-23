//! A small picture: 8-bit palette canvas, text in a 5 by 7 font, and a PNG writer.

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
    pub palette: Vec<(u8, u8, u8)>,
}

/// Printable ASCII, five columns a letter, lowest bit on top.
const FONT: &[u8; 475] = b"\x00\x00\x00\x00\x00\x00\x00\x5f\x00\x00\x00\x07\x00\x07\x00\x14\x7f\x14\x7f\x14\x24\x2a\x7f\x2a\x12\x23\x13\x08\x64\x62\x36\x49\x56\x20\x50\x00\x08\x07\x03\x00\x00\x1c\x22\x41\x00\x00\x41\x22\x1c\x00\x2a\x1c\x7f\x1c\x2a\x08\x08\x3e\x08\x08\x00\x80\x70\x30\x00\x08\x08\x08\x08\x08\x00\x00\x60\x60\x00\x20\x10\x08\x04\x02\x3e\x51\x49\x45\x3e\x00\x42\x7f\x40\x00\x72\x49\x49\x49\x46\x21\x41\x49\x4d\x33\x18\x14\x12\x7f\x10\x27\x45\x45\x45\x39\x3c\x4a\x49\x49\x31\x41\x21\x11\x09\x07\x36\x49\x49\x49\x36\x46\x49\x49\x29\x1e\x00\x00\x14\x00\x00\x00\x40\x34\x00\x00\x00\x08\x14\x22\x41\x14\x14\x14\x14\x14\x00\x41\x22\x14\x08\x02\x01\x59\x09\x06\x3e\x41\x5d\x59\x4e\x7c\x12\x11\x12\x7c\x7f\x49\x49\x49\x36\x3e\x41\x41\x41\x22\x7f\x41\x41\x41\x3e\x7f\x49\x49\x49\x41\x7f\x09\x09\x09\x01\x3e\x41\x41\x51\x73\x7f\x08\x08\x08\x7f\x00\x41\x7f\x41\x00\x20\x40\x41\x3f\x01\x7f\x08\x14\x22\x41\x7f\x40\x40\x40\x40\x7f\x02\x1c\x02\x7f\x7f\x04\x08\x10\x7f\x3e\x41\x41\x41\x3e\x7f\x09\x09\x09\x06\x3e\x41\x51\x21\x5e\x7f\x09\x19\x29\x46\x26\x49\x49\x49\x32\x03\x01\x7f\x01\x03\x3f\x40\x40\x40\x3f\x1f\x20\x40\x20\x1f\x3f\x40\x38\x40\x3f\x63\x14\x08\x14\x63\x03\x04\x78\x04\x03\x61\x59\x49\x4d\x43\x00\x7f\x41\x41\x41\x02\x04\x08\x10\x20\x00\x41\x41\x41\x7f\x04\x02\x01\x02\x04\x40\x40\x40\x40\x40\x00\x03\x07\x08\x00\x20\x54\x54\x78\x40\x7f\x28\x44\x44\x38\x38\x44\x44\x44\x28\x38\x44\x44\x28\x7f\x38\x54\x54\x54\x18\x00\x08\x7e\x09\x02\x18\xa4\xa4\x9c\x78\x7f\x08\x04\x04\x78\x00\x44\x7d\x40\x00\x20\x40\x40\x3d\x00\x7f\x10\x28\x44\x00\x00\x41\x7f\x40\x00\x7c\x04\x78\x04\x78\x7c\x08\x04\x04\x78\x38\x44\x44\x44\x38\xfc\x18\x24\x24\x18\x18\x24\x24\x18\xfc\x7c\x08\x04\x04\x08\x48\x54\x54\x54\x24\x04\x04\x3f\x44\x24\x3c\x40\x40\x20\x7c\x1c\x20\x40\x20\x1c\x3c\x40\x30\x40\x3c\x44\x28\x10\x28\x44\x4c\x90\x90\x90\x7c\x44\x64\x54\x4c\x44\x00\x08\x36\x41\x00\x00\x00\x77\x00\x00\x00\x41\x36\x08\x00\x02\x01\x02\x04\x02";

impl Canvas {
    pub fn new(w: usize, h: usize, palette: Vec<(u8, u8, u8)>) -> Canvas {
        Canvas { w, h, px: vec![0; w * h], palette }
    }

    pub fn dot(&mut self, x: i64, y: i64, c: u8) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let at = y as usize * self.w + x as usize;
            self.px[at] = c;
        }
    }

    pub fn fill(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, c: u8) {
        let mut y = y0.max(0);
        while y <= y1 && y < self.h as i64 {
            let mut x = x0.max(0);
            while x <= x1 && x < self.w as i64 {
                self.dot(x, y, c);
                x += 1;
            }
            y += 1;
        }
    }

    /// Text with its top left corner at (x, y), `s` pixels a dot, on a plate of colour `back`.
    pub fn text(&mut self, x: i64, y: i64, s: i64, t: &str, c: u8, back: Option<u8>) {
        if let Some(b) = back {
            self.fill(x - s, y - s, x + Canvas::text_width(t, s), y + 7 * s, b);
        }
        let mut x = x;
        for &b in t.as_bytes() {
            let k = if b >= 32 && b < 127 { b as usize - 32 } else { 31 };
            let mut col = 0;
            while col < 5 {
                let bits = FONT[k * 5 + col];
                let mut row = 0;
                while row < 8 {
                    if bits & (1 << row) != 0 {
                        let px = x + col as i64 * s;
                        let py = y + row as i64 * s;
                        self.fill(px, py, px + s - 1, py + s - 1, c);
                    }
                    row += 1;
                }
                col += 1;
            }
            x += 6 * s;
        }
    }

    pub fn text_width(t: &str, s: i64) -> i64 {
        t.len() as i64 * 6 * s
    }

    pub fn png(&self) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
        let mut head = Vec::new();
        be(&mut head, self.w as u32);
        be(&mut head, self.h as u32);
        head.extend_from_slice(&[8, 3, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &head);
        let mut pal = Vec::new();
        for p in &self.palette {
            pal.extend_from_slice(&[p.0, p.1, p.2]);
        }
        chunk(&mut out, b"PLTE", &pal);
        let mut raw = Vec::with_capacity((self.w + 1) * self.h);
        let mut y = 0;
        while y < self.h {
            raw.push(0);
            raw.extend_from_slice(&self.px[y * self.w..(y + 1) * self.w]);
            y += 1;
        }
        chunk(&mut out, b"IDAT", &deflate(&raw, self.w + 1));
        chunk(&mut out, b"IEND", &[]);
        out
    }
}

fn be(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&[(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]);
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    be(out, data.len() as u32);
    let start = out.len();
    out.extend_from_slice(name);
    out.extend_from_slice(data);
    let mut c = u32::MAX;
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut v = n as u32;
        let mut k = 0;
        while k < 8 {
            v = if v & 1 != 0 { 0xedb88320 ^ (v >> 1) } else { v >> 1 };
            k += 1;
        }
        table[n] = v;
        n += 1;
    }
    for &b in &out[start..] {
        c = table[((c ^ b as u32) & 255) as usize] ^ (c >> 8);
    }
    be(out, !c);
}

struct Bits {
    out: Vec<u8>,
    hold: u32,
    n: u32,
}

impl Bits {
    fn put(&mut self, v: u32, n: u32) {
        self.hold |= v << self.n;
        self.n += n;
        while self.n >= 8 {
            self.out.push(self.hold as u8);
            self.hold >>= 8;
            self.n -= 8;
        }
    }

    /// A Huffman code goes in with its first bit first.
    fn code(&mut self, v: u32, n: u32) {
        let mut r = 0;
        let mut k = 0;
        while k < n {
            r |= ((v >> k) & 1) << (n - 1 - k);
            k += 1;
        }
        self.put(r, n);
    }

    fn symbol(&mut self, s: u32) {
        if s < 144 {
            self.code(48 + s, 8);
        } else if s < 256 {
            self.code(400 + s - 144, 9);
        } else if s < 280 {
            self.code(s - 256, 7);
        } else {
            self.code(192 + s - 280, 8);
        }
    }
}

/// zlib data with the fixed codes. Matches are only looked for one byte and one row back, which
/// is where a drawing repeats itself.
fn deflate(raw: &Vec<u8>, row: usize) -> Vec<u8> {
    let mut b = Bits { out: vec![0x78, 0x01], hold: 0, n: 0 };
    b.put(1, 1);
    b.put(1, 2);
    let run = |at: usize, back: usize| -> usize {
        if at < back {
            return 0;
        }
        let mut n = 0;
        while n < 258 && at + n < raw.len() && raw[at + n] == raw[at + n - back] {
            n += 1;
        }
        n
    };
    let mut k = 0;
    while k < raw.len() {
        let (a, c) = (run(k, row), run(k, 1));
        let (n, back) = if a >= c { (a, row) } else { (c, 1) };
        if n < 4 {
            b.symbol(raw[k] as u32);
            k += 1;
            continue;
        }
        // Length code: 257 + ..., in groups of four per extra bit.
        let v = n as u32 - 3;
        if n == 258 {
            b.symbol(285);
        } else if v < 8 {
            b.symbol(257 + v);
        } else {
            let e = 29 - v.leading_zeros();
            b.symbol(257 + 4 * (e + 1) + ((v >> e) & 3));
            b.put(v & ((1 << e) - 1), e);
        }
        let d = back as u32 - 1;
        if d < 4 {
            b.code(d, 5);
        } else {
            let e = 30 - d.leading_zeros();
            b.code(2 * (e + 1) + ((d >> e) & 1), 5);
            b.put(d & ((1 << e) - 1), e);
        }
        k += n;
    }
    b.symbol(256);
    if b.n > 0 {
        b.put(0, 8 - b.n);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &x in raw {
        s1 = (s1 + x as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    be(&mut b.out, (s2 << 16) | s1);
    b.out
}
