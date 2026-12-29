//! Reading and writing SwiftRoute's line-based text files. A line is whitespace-separated tokens; `#`
//! starts a comment. Everything is ASCII, and numbers are plain integers.

pub struct Line {
    pub number: usize,
    pub words: Vec<Vec<u8>>,
}

pub fn lines(bytes: &[u8]) -> Vec<Line> {
    let mut out = Vec::new();
    let mut words: Vec<Vec<u8>> = Vec::new();
    let mut word: Vec<u8> = Vec::new();
    let mut number = 1;
    let mut comment = false;
    let mut k = 0;
    while k <= bytes.len() {
        let b = if k < bytes.len() { bytes[k] } else { b'\n' };
        k += 1;
        if b == b'\n' {
            if !word.is_empty() {
                words.push(word);
                word = Vec::new();
            }
            if !words.is_empty() {
                out.push(Line { number, words });
                words = Vec::new();
            }
            number += 1;
            comment = false;
            continue;
        }
        if comment {
            continue;
        }
        // `#` starts a comment, but not inside a word (a net may be called BOOTSEL#), nor as `#12` after
        // another word, which is a net by its number.
        if b == b'#' && word.is_empty() && (words.is_empty() || !bytes.get(k).is_some_and(|c| c.is_ascii_digit())) {
            comment = true;
            continue;
        }
        if b == b' ' || b == b'\t' || b == b'\r' {
            if !word.is_empty() {
                words.push(word);
                word = Vec::new();
            }
            continue;
        }
        word.push(b);
    }
    out
}

pub fn is(word: &[u8], text: &str) -> bool {
    word == text.as_bytes()
}

/// Is this the first word of a SwiftRoute file of this kind (`board`, `routes`, ...)? Files from before
/// 2026-12-23 say `wend-`, the project's first name, and so does the KiCad bridge.
pub fn header(word: &[u8], kind: &str) -> bool {
    let rest = word.strip_prefix(b"swiftroute-").or_else(|| word.strip_prefix(b"wend-"));
    rest == Some(kind.as_bytes())
}

pub fn string(word: &[u8]) -> String {
    let mut v = Vec::new();
    for &b in word {
        v.push(b);
    }
    match String::from_utf8(v) {
        Ok(s) => s,
        Err(_) => String::from("?"),
    }
}

pub fn same(a: &str, b: &str) -> bool {
    a.as_bytes() == b.as_bytes()
}

pub fn int(word: &[u8]) -> Result<i64, String> {
    let mut k = 0;
    let mut negative = false;
    if !word.is_empty() && (word[0] == b'-' || word[0] == b'+') {
        negative = word[0] == b'-';
        k = 1;
    }
    if k >= word.len() {
        return Err(format!("expected a number, found `{}`", string(word)));
    }
    let mut value: i64 = 0;
    while k < word.len() {
        let b = word[k];
        if b < b'0' || b > b'9' {
            return Err(format!("expected a number, found `{}`", string(word)));
        }
        if value > 100_000_000_000_000 {
            return Err(format!("number too large: `{}`", string(word)));
        }
        value = value * 10 + (b - b'0') as i64;
        k += 1;
    }
    Ok(if negative { -value } else { value })
}

pub fn nat(word: &[u8]) -> Result<u64, String> {
    let v = int(word)?;
    if v < 0 {
        return Err(format!("expected a non-negative number, found `{}`", string(word)));
    }
    Ok(v as u64)
}

/// `a,b` or `a,b,c`: numbers separated by commas.
pub fn tuple(word: &[u8]) -> Result<Vec<i64>, String> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut k = 0;
    while k <= word.len() {
        if k == word.len() || word[k] == b',' {
            parts.push(int(&word[start..k])?);
            start = k + 1;
        }
        k += 1;
    }
    Ok(parts)
}

pub fn read(path: &str) -> Result<Vec<u8>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(_) => Err(format!("cannot read `{}`", path)),
    }
}

pub fn write(path: &str, text: &String) -> Result<(), String> {
    match std::fs::write(path, text.as_bytes()) {
        Ok(()) => Ok(()),
        Err(_) => Err(format!("cannot write `{}`", path)),
    }
}

/// Nanometres as millimetres with three decimals, for people.
/// A length in mm with up to 6 decimals ("12.5", "-0.125"), as nanometres.
pub fn parse_mm(word: &[u8]) -> Result<i64, String> {
    let mut k = 0;
    let neg = !word.is_empty() && word[0] == b'-';
    if neg {
        k = 1;
    }
    let mut whole: i64 = 0;
    let mut digits = 0;
    while k < word.len() && word[k] >= b'0' && word[k] <= b'9' {
        if whole > 1_000_000 {
            return Err(format!("`{}` is too large", string(word)));
        }
        whole = whole * 10 + (word[k] - b'0') as i64;
        k += 1;
        digits += 1;
    }
    let mut frac: i64 = 0;
    let mut scale: i64 = 1_000_000;
    if k < word.len() && word[k] == b'.' {
        k += 1;
        while k < word.len() && word[k] >= b'0' && word[k] <= b'9' {
            if scale > 1 {
                scale /= 10;
                frac += (word[k] - b'0') as i64 * scale;
            }
            k += 1;
            digits += 1;
        }
    }
    if digits == 0 || k != word.len() {
        return Err(format!("`{}` is not a length in mm", string(word)));
    }
    let v = whole * 1_000_000 + frac;
    Ok(if neg { -v } else { v })
}

pub fn mm(nm: i64) -> String {
    let sign = if nm < 0 { "-" } else { "" };
    let a = if nm < 0 { -nm } else { nm };
    let whole = a / 1_000_000;
    let frac = (a % 1_000_000) / 1000;
    let mut f = format!("{}", frac);
    while f.len() < 3 {
        f = format!("0{}", f);
    }
    format!("{}{}.{}", sign, whole, f)
}

/// A small, deterministic random generator (xorshift64*), so runs repeat for a seed.
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng { state: seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) | 1 }
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(2685821657736338717)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_inside_a_name_is_no_comment() {
        let all = lines(b"net 5 /BOOTSEL# Default # five\n# all of this\nskip #12\n#neck 9\n");
        let words: Vec<Vec<String>> = all.iter().map(|l| l.words.iter().map(|w| string(w)).collect()).collect();
        assert_eq!(words, [vec!["net", "5", "/BOOTSEL#", "Default"], vec!["skip", "#12"]]);
    }
}
