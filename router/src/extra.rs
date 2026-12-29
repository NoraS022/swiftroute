//! What a Specctra file can't say, from a JSON file beside it: rules, holes, the layer stack, and what
//! each net carries, makes and stands (docs/EXTRA.md). The electrical part has the same keys as the
//! spec that the KiCad bridge and tools/elec.py read, and is worked out by the same formulas.
//!
//! `null` means "not known yet" and a line that starts with `//` is a comment, so a half-filled form
//! can be used. A key or a name that doesn't fit is an error or a note, never silently dropped.

use crate::text;
use std::collections::BTreeSet;
use std::fmt::Write;

// ---- JSON

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Flag(bool),
    Number(f64),
    Text(String),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    line: usize,
}

impl Reader<'_> {
    fn wrong(&self, what: &str) -> String {
        format!("line {}: {}", self.line, what)
    }

    fn skip(&mut self) {
        while let Some(c) = self.b.get(self.at) {
            if *c == b'\n' {
                self.line += 1;
            } else if self.b[self.at..].starts_with(b"//") && self.b[..self.at].iter().rev().take_while(|c| **c != b'\n').all(|c| c.is_ascii_whitespace()) {
                while self.b.get(self.at + 1).is_some_and(|c| *c != b'\n') {
                    self.at += 1;
                }
            } else if !c.is_ascii_whitespace() {
                return;
            }
            self.at += 1;
        }
    }

    fn peek(&mut self) -> u8 {
        self.skip();
        self.b.get(self.at).copied().unwrap_or(0)
    }

    fn string(&mut self) -> Result<String, String> {
        let mut out: Vec<u8> = Vec::new();
        self.at += 1;
        loop {
            let c = match self.b.get(self.at) {
                None | Some(b'\n') => return Err(self.wrong("a text without its closing quote")),
                Some(c) => *c,
            };
            self.at += 1;
            if c == b'"' {
                return String::from_utf8(out).map_err(|_| self.wrong("not UTF-8"));
            }
            if c != b'\\' {
                out.push(c);
                continue;
            }
            let e = self.b.get(self.at).copied().unwrap_or(0);
            self.at += 1;
            let u = match e {
                b'"' | b'\\' | b'/' => e as char,
                b'n' => '\n',
                b't' => '\t',
                b'r' => '\r',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'u' => {
                    let h = self.b.get(self.at..self.at + 4).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u32::from_str_radix(h, 16).ok());
                    self.at += 4;
                    h.and_then(char::from_u32).ok_or_else(|| self.wrong("a \\u that is no character; write the character itself"))?
                }
                _ => return Err(self.wrong("a backslash in a text is written twice: \"\\\\+3V3\"")),
            };
            out.extend(u.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 20 {
            return Err(self.wrong("nested too deep"));
        }
        match self.peek() {
            b'{' => {
                let mut m: Vec<(String, Value)> = Vec::new();
                self.at += 1;
                if self.peek() == b'}' {
                    self.at += 1;
                    return Ok(Value::Map(m));
                }
                loop {
                    if self.peek() != b'"' {
                        return Err(self.wrong("expected a \"key\" (is there a comma after the last one?)"));
                    }
                    let k = self.string()?;
                    if self.peek() != b':' {
                        return Err(self.wrong(&format!("expected `:` after \"{}\"", k)));
                    }
                    self.at += 1;
                    if m.iter().any(|x| x.0 == k) {
                        return Err(self.wrong(&format!("\"{}\" is there twice", k)));
                    }
                    let v = self.value(depth + 1)?;
                    m.push((k, v));
                    match self.peek() {
                        b',' => self.at += 1,
                        b'}' => break,
                        _ => return Err(self.wrong("expected `,` or `}`")),
                    }
                }
                self.at += 1;
                Ok(Value::Map(m))
            }
            b'[' => {
                let mut v = Vec::new();
                self.at += 1;
                if self.peek() == b']' {
                    self.at += 1;
                    return Ok(Value::List(v));
                }
                loop {
                    v.push(self.value(depth + 1)?);
                    match self.peek() {
                        b',' => self.at += 1,
                        b']' => break,
                        _ => return Err(self.wrong("expected `,` or `]`")),
                    }
                }
                self.at += 1;
                Ok(Value::List(v))
            }
            b'"' => Ok(Value::Text(self.string()?)),
            0 => Err(self.wrong("the file ends too early")),
            _ => {
                let from = self.at;
                while self.b.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) {
                    self.at += 1;
                }
                let w = std::str::from_utf8(&self.b[from..self.at]).unwrap_or("");
                match w {
                    "null" => Ok(Value::Null),
                    "true" => Ok(Value::Flag(true)),
                    "false" => Ok(Value::Flag(false)),
                    _ => match w.parse::<f64>() {
                        Ok(n) if n.is_finite() && w.starts_with(|c: char| c == '-' || c.is_ascii_digit()) => Ok(Value::Number(n)),
                        _ => Err(self.wrong(&format!("expected a value, found `{}`", if w.is_empty() { (self.b[from] as char).to_string() } else { w.to_string() }))),
                    },
                }
            }
        }
    }
}

fn parse(src: &[u8]) -> Result<Value, String> {
    let mut r = Reader { b: src, at: 0, line: 1 };
    let v = r.value(0)?;
    if r.peek() != 0 || r.at < src.len() {
        return Err(r.wrong("something follows the closing `}`"));
    }
    Ok(v)
}

// ---- What may stand where

enum Kind {
    /// 0 or more.
    Number,
    /// More than 0.
    Some,
    /// 0 to 100 mm.
    Length,
    Lengths,
    Count,
    Flag,
    Text,
    Texts,
    /// Numbers by a name or pattern.
    Table(&'static Kind),
    /// Loads: pins, or pins with their shares.
    Loads,
    Percent,
    Object(&'static [(&'static str, Kind)]),
    Objects(&'static [(&'static str, Kind)]),
}

const CURRENT: &[(&str, Kind)] = &[("avg", Kind::Some), ("max", Kind::Some), ("from", Kind::Texts), ("to", Kind::Loads), ("drop_mv", Kind::Some)];
const SWITCH: &[(&str, Kind)] = &[("dv", Kind::Number), ("di", Kind::Number), ("tr", Kind::Some), ("at", Kind::Texts), ("reach", Kind::Some), ("spares", Kind::Texts)];
const NET: &[(&str, Kind)] = &[
    ("current", Kind::Object(CURRENT)),
    ("switch", Kind::Object(SWITCH)),
    ("noise_mv", Kind::Some),
    ("z", Kind::Some),
    ("c", Kind::Some),
    ("nh", Kind::Some),
    ("ohms", Kind::Some),
    ("fast", Kind::Flag),
    ("bare_mm", Kind::Some),
    ("ignore", Kind::Texts),
    ("width_mm", Kind::Length),
    ("clearance_mm", Kind::Length),
    ("priority", Kind::Count),
    ("layers", Kind::Table(&Kind::Percent)),
    ("pours", Kind::Texts),
];
const BOARD: &[(&str, Kind)] = &[
    ("edge_mm", Kind::Length),
    ("hole_clearance_mm", Kind::Length),
    ("copper_mm", Kind::Lengths),
    ("gaps_mm", Kind::Lengths),
    ("er", Kind::Lengths),
    ("mask_mm", Kind::Length),
    ("mask_er", Kind::Some),
    ("pad_holes_mm", Kind::Table(&Kind::Length)),
    ("via_holes_mm", Kind::Table(&Kind::Length)),
];
const PAIR: &[(&str, Kind)] = &[("nets", Kind::Texts), ("gap_mm", Kind::Length), ("ohms", Kind::Some), ("mismatch_mm", Kind::Some), ("area_mm2", Kind::Some)];
const MATCH: &[(&str, Kind)] = &[("name", Kind::Text), ("nets", Kind::Texts), ("tolerance_mm", Kind::Length), ("length_mm", Kind::Number)];
const NETS: Kind = Kind::Table(&Kind::Object(NET));
const TOP: &[(&str, Kind)] = &[
    ("board", Kind::Object(BOARD)),
    ("ground", Kind::Text),
    ("heat_k", Kind::Some),
    ("via_k", Kind::Some),
    ("nets", NETS),
    ("pairs", Kind::Objects(PAIR)),
    ("match", Kind::Objects(MATCH)),
];

/// Checks `v` against `kind` and takes out what is null, noting where.
fn check(v: &mut Value, kind: &Kind, path: &str, nulls: &mut Vec<String>) -> Result<(), String> {
    let number = |v: &Value, ok: &dyn Fn(f64) -> bool, what: &str| match v {
        Value::Number(n) if ok(*n) => Ok(()),
        _ => Err(format!("{}: expected {}", path, what)),
    };
    let clean = |m: &mut Vec<(String, Value)>, kind_of: &dyn Fn(&str) -> Result<Option<&'static Kind>, String>, nulls: &mut Vec<String>| -> Result<(), String> {
        for (k, x) in m.iter_mut().filter(|x| x.0 != "about") {
            let here = if path.is_empty() { k.clone() } else { format!("{}.{}", path, k) };
            if *x == Value::Null {
                nulls.push(here);
            } else if let Some(kind) = kind_of(k)? {
                check(x, kind, &here, nulls)?;
            }
        }
        m.retain(|x| x.0 != "about" && x.1 != Value::Null);
        Ok(())
    };
    let of_fields = |fields: &'static [(&'static str, Kind)]| {
        move |k: &str| match fields.iter().find(|f| f.0 == k) {
            Some(f) => Ok(Some(&f.1)),
            None => Err(format!("{}: there is no `{}` here; it takes {}", if path.is_empty() { "the file" } else { path }, k, fields.iter().map(|f| f.0).collect::<Vec<_>>().join(", "))),
        }
    };
    match kind {
        Kind::Number => number(v, &|n| n >= 0.0, "a number, 0 or more"),
        Kind::Some => number(v, &|n| n > 0.0, "a number above 0"),
        Kind::Length => number(v, &|n| (0.0..=100.0).contains(&n), "millimetres, 0 to 100"),
        Kind::Percent => number(v, &|n| (100.0..=100_000.0).contains(&n), "percent, 100 (normal) or more"),
        Kind::Count => number(v, &|n| (0.0..=1000.0).contains(&n) && n.fract() == 0.0, "a whole number, 0 to 1000"),
        Kind::Flag => if matches!(v, Value::Flag(_)) { Ok(()) } else { Err(format!("{}: expected true or false", path)) },
        Kind::Text => if matches!(v, Value::Text(_)) { Ok(()) } else { Err(format!("{}: expected a text", path)) },
        Kind::Texts | Kind::Lengths => match v {
            Value::List(l) => {
                if l.contains(&Value::Null) {
                    // Half a list says nothing about which half.
                    nulls.push(String::from(path));
                    *v = Value::List(Vec::new());
                    return Ok(());
                }
                let one = if matches!(kind, Kind::Texts) { &Kind::Text } else { &Kind::Length };
                l.iter_mut().try_for_each(|x| check(x, one, path, nulls))
            }
            _ => Err(format!("{}: expected a list, [...]", path)),
        },
        Kind::Loads => match v {
            Value::List(_) => check(v, &Kind::Texts, path, nulls),
            Value::Map(_) => check(v, &Kind::Table(&Kind::Number), path, nulls),
            _ => Err(format!("{}: expected pins, [\"U1.4\"], or pins with shares, {{\"U1.4\": 2}}", path)),
        },
        Kind::Table(one) => match v {
            Value::Map(m) => clean(m, &|_| Ok(Some(*one)), nulls),
            _ => Err(format!("{}: expected {{...}}", path)),
        },
        Kind::Object(fields) => match v {
            Value::Map(m) => clean(m, &of_fields(fields), nulls),
            _ => Err(format!("{}: expected {{...}}", path)),
        },
        Kind::Objects(fields) => match v {
            Value::List(l) => {
                for (k, x) in l.iter_mut().enumerate() {
                    match x {
                        Value::Map(m) => clean(m, &of_fields(fields), nulls)?,
                        _ => return Err(format!("{}: item {} should be {{...}}", path, k + 1)),
                    }
                }
                Ok(())
            }
            _ => Err(format!("{}: expected a list, [...]", path)),
        },
    }
}

// ---- Patterns for names: the part of regular expressions that Python's and these have in common

#[derive(Debug)]
enum Piece {
    Char(char),
    Any,
    Set(bool, Vec<(char, char)>),
    Group(Vec<Sequence>),
}

type Sequence = Vec<(Piece, usize, usize)>;

pub struct Pattern(Vec<Sequence>);

fn escaped(c: char) -> Option<Vec<(char, char)>> {
    match c {
        'd' => Some(vec![('0', '9')]),
        'w' => Some(vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')]),
        's' => Some(vec![(' ', ' '), ('\t', '\r')]),
        c if c.is_alphanumeric() => None,
        c => Some(vec![(c, c)]),
    }
}

fn choices(p: &[char], at: &mut usize, depth: usize) -> Result<Vec<Sequence>, String> {
    let mut all = vec![Vec::new()];
    if depth > 20 {
        return Err(String::from("too many brackets"));
    }
    while *at < p.len() && p[*at] != ')' {
        let c = p[*at];
        *at += 1;
        let piece = match c {
            '|' => {
                all.push(Vec::new());
                continue;
            }
            '.' => Piece::Any,
            '(' => {
                if p.get(*at) == Some(&'?') {
                    if p.get(*at + 1) != Some(&':') {
                        return Err(String::from("`(?` isn't supported"));
                    }
                    *at += 2;
                }
                let g = choices(p, at, depth + 1)?;
                if p.get(*at) != Some(&')') {
                    return Err(String::from("a `(` without its `)`"));
                }
                *at += 1;
                Piece::Group(g)
            }
            '[' => {
                let not = p.get(*at) == Some(&'^');
                *at += not as usize;
                let mut set = Vec::new();
                loop {
                    let mut a = *p.get(*at).ok_or("a `[` without its `]`")?;
                    *at += 1;
                    if a == ']' && !set.is_empty() {
                        break;
                    }
                    if a == '\\' {
                        a = *p.get(*at).ok_or("a `[` without its `]`")?;
                        *at += 1;
                        let e = escaped(a).ok_or_else(|| format!("`\\{}` isn't supported", a))?;
                        if e.len() > 1 || e[0].0 != e[0].1 {
                            set.extend(e);
                            continue;
                        }
                    }
                    if p.get(*at) == Some(&'-') && p.get(*at + 1).is_some_and(|b| *b != ']') {
                        set.push((a, p[*at + 1]));
                        *at += 2;
                    } else {
                        set.push((a, a));
                    }
                }
                Piece::Set(not, set)
            }
            '\\' => {
                let e = *p.get(*at).ok_or("a `\\` at the end")?;
                *at += 1;
                Piece::Set(false, escaped(e).ok_or_else(|| format!("`\\{}` isn't supported", e))?)
            }
            '^' | '$' => return Err(format!("no `{}` needed: a pattern always covers the whole name", c)),
            '*' | '+' | '?' => return Err(format!("`{}` has nothing to repeat; for the character itself write `\\\\{}`", c, c)),
            c => Piece::Char(c),
        };
        let mut repeat = None;
        match p.get(*at) {
            Some('*') => repeat = Some((0, usize::MAX, 1)),
            Some('+') => repeat = Some((1, usize::MAX, 1)),
            Some('?') => repeat = Some((0, 1, 1)),
            Some('{') => {
                // Only {2}, {2,} and {2,5} repeat; any other brace is itself.
                if let Some(n) = p[*at..].iter().position(|c| *c == '}') {
                    let inner: String = p[*at + 1..*at + n].iter().collect();
                    let (a, b) = inner.split_once(',').unwrap_or((&inner, &inner));
                    let most = if b.is_empty() && inner.contains(',') { Ok(u16::MAX) } else { b.parse::<u16>() };
                    if let (Ok(a), Ok(b)) = (a.parse::<u16>(), most) {
                        repeat = Some((a as usize, b as usize, n + 1));
                    }
                }
            }
            _ => {}
        }
        let (mut lo, mut hi) = (1, 1);
        if let Some((a, b, len)) = repeat {
            (lo, hi) = (a, b);
            *at += len;
            if matches!(p.get(*at), Some('*' | '+' | '?')) {
                return Err(String::from("two repeats in a row"));
            }
        }
        all.last_mut().unwrap().push((piece, lo, hi));
    }
    Ok(all)
}

/// Where a match that starts at one of `from` can end.
fn ends(all: &[Sequence], t: &[char], from: &BTreeSet<usize>) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    for s in all {
        let mut cur = from.clone();
        for (piece, lo, hi) in s {
            let mut done = BTreeSet::new();
            let mut k = 0;
            loop {
                if k >= *lo {
                    let before = done.len();
                    done.extend(&cur);
                    if done.len() == before {
                        break; // nothing new: more rounds won't help
                    }
                }
                if k == *hi || cur.is_empty() {
                    break;
                }
                cur = match piece {
                    Piece::Group(g) => ends(g, t, &cur),
                    one => cur.iter().filter(|p| t.get(**p).is_some_and(|c| match one {
                        Piece::Char(x) => x == c,
                        Piece::Set(not, set) => set.iter().any(|(a, b)| a <= c && c <= b) != *not,
                        _ => true,
                    })).map(|p| p + 1).collect(),
                };
                k += 1;
            }
            cur = done;
        }
        out.extend(cur);
    }
    out
}

impl Pattern {
    pub fn new(p: &str) -> Result<Pattern, String> {
        let c: Vec<char> = p.chars().collect();
        let mut at = 0;
        let all = choices(&c, &mut at, 0).and_then(|a| if at < c.len() { Err(String::from("a `)` without its `(`")) } else { Ok(a) });
        all.map(Pattern)
    }

    pub fn fits(&self, name: &str) -> bool {
        let t: Vec<char> = name.chars().collect();
        ends(&self.0, &t, &BTreeSet::from([0])).contains(&t.len())
    }
}

/// Which of `names` (each with its other spellings) a key means: the one that is called exactly that,
/// or else all that the pattern fits.
fn picks(key: &str, names: &[Vec<String>]) -> Result<Vec<usize>, String> {
    if let Some(k) = names.iter().position(|n| n.iter().any(|x| x == key)) {
        return Ok(vec![k]);
    }
    let p = Pattern::new(key).map_err(|e| format!("no net is called `{}`, and it isn't a pattern either: {}", key, e))?;
    Ok((0..names.len()).filter(|k| names[*k].iter().any(|n| p.fits(n))).collect())
}

// ---- The file

type Map = Vec<(String, Value)>;

fn get<'a>(m: &'a Map, key: &str) -> Option<&'a Value> {
    m.iter().find(|x| x.0 == key).map(|x| &x.1)
}

fn num(m: &Map, key: &str) -> Option<f64> {
    match get(m, key) {
        Some(Value::Number(n)) => Some(*n),
        _ => None,
    }
}

fn map<'a>(m: &'a Map, key: &str) -> Option<&'a Map> {
    match get(m, key) {
        Some(Value::Map(x)) => Some(x),
        _ => None,
    }
}

fn texts(m: &Map, key: &str) -> Vec<String> {
    match get(m, key) {
        Some(Value::List(l)) => l.iter().filter_map(|v| if let Value::Text(t) = v { Some(t.clone()) } else { None }).collect(),
        _ => Vec::new(),
    }
}

fn numbers(m: &Map, key: &str) -> Vec<f64> {
    match get(m, key) {
        Some(Value::List(l)) => l.iter().filter_map(|v| if let Value::Number(n) = v { Some(*n) } else { None }).collect(),
        _ => Vec::new(),
    }
}

const MM: f64 = 1e6;

fn nm(v: f64) -> u64 {
    (v * MM).round() as u64
}

pub struct Pair {
    pub nets: (usize, usize),
    pub gap: Option<u64>,
    pub ohms: Option<f64>,
}

pub struct Match {
    pub name: String,
    pub nets: Vec<usize>,
    pub tolerance: u64,
    pub length: u64,
}

/// The file, fitted to a board's nets. Net numbers start at 1, as in the board file.
pub struct Extra {
    pub path: String,
    board: Map,
    top: Map,
    /// By net; 0 is empty.
    nets: Vec<Map>,
    pub pairs: Vec<Pair>,
    pub matches: Vec<Match>,
    pub ground: usize,
    pub copper: Vec<f64>,
    pub gaps: Vec<f64>,
    pub notes: Vec<String>,
    nulls: Vec<String>,
}

impl Extra {
    /// `names[k]` are the spellings of net k + 1.
    pub fn read(path: &str, names: &[Vec<String>], layers: &[String]) -> Result<Extra, String> {
        let mut v = parse(&text::read(path)?).map_err(|e| format!("{}: {}", path, e))?;
        let mut nulls = Vec::new();
        check(&mut v, &Kind::Object(TOP), "", &mut nulls).map_err(|e| format!("{}: {}", path, e))?;
        let top = if let Value::Map(m) = v { m } else { Vec::new() };
        Extra::fit(path, top, nulls, names, layers).map_err(|e| format!("{}: {}", path, e))
    }

    fn fit(path: &str, top: Map, nulls: Vec<String>, names: &[Vec<String>], layers: &[String]) -> Result<Extra, String> {
        let mut notes = Vec::new();
        let mut nets: Vec<Map> = vec![Vec::new(); names.len() + 1];
        for (key, spec) in map(&top, "nets").unwrap_or(&Vec::new()) {
            let hit = picks(key, names).map_err(|e| format!("nets: {}", e))?;
            if hit.is_empty() {
                notes.push(format!("no net is called or matches `{}`", key));
            }
            let Value::Map(spec) = spec else { continue };
            for k in hit {
                for (f, v) in spec {
                    match (nets[k + 1].iter_mut().find(|x| x.0 == *f), v) {
                        // Later entries add to earlier ones.
                        (Some((_, Value::Map(old))), Value::Map(new)) => {
                            for (a, b) in new {
                                old.retain(|x| x.0 != *a);
                                old.push((a.clone(), b.clone()));
                            }
                        }
                        (Some(old), _) => old.1 = v.clone(),
                        (None, _) => nets[k + 1].push((f.clone(), v.clone())),
                    }
                }
            }
        }
        for n in &nets {
            for l in texts(n, "pours").iter().chain(map(n, "layers").unwrap_or(&Vec::new()).iter().map(|x| &x.0)) {
                if !layers.contains(l) {
                    return Err(format!("there is no layer `{}`; the board has {}", l, layers.join(", ")));
                }
            }
        }
        let one = |n: &String| names.iter().position(|x| x.contains(n)).map(|k| k + 1);
        let mut pairs: Vec<Pair> = Vec::new();
        if let Some(Value::List(l)) = get(&top, "pairs") {
            for p in l {
                let Value::Map(p) = p else { continue };
                let two = texts(p, "nets");
                match two.iter().map(one).collect::<Option<Vec<usize>>>().as_deref() {
                    Some([a, b]) if a != b => pairs.push(Pair { nets: (*a, *b), gap: num(p, "gap_mm").map(nm).filter(|g| *g > 0), ohms: num(p, "ohms") }),
                    _ if two.is_empty() => {}
                    _ => notes.push(format!("the pair {} isn't two nets of this board", two.join(" / "))),
                }
            }
        }
        let mut matches = Vec::new();
        if let Some(Value::List(l)) = get(&top, "match") {
            for m in l {
                let Value::Map(m) = m else { continue };
                let mut members: Vec<usize> = Vec::new();
                for t in texts(m, "nets") {
                    let hit = picks(&t, names).map_err(|e| format!("match: {}", e))?;
                    if hit.is_empty() {
                        notes.push(format!("no net is called or matches `{}`", t));
                    }
                    members.extend(hit.iter().map(|k| k + 1));
                }
                members.sort();
                members.dedup();
                if members.len() > 1 {
                    let name = if let Some(Value::Text(t)) = get(m, "name") { t.clone() } else { format!("match{}", matches.len() + 1) };
                    matches.push(Match { name, nets: members, tolerance: nm(num(m, "tolerance_mm").unwrap_or(0.5)), length: nm(num(m, "length_mm").unwrap_or(0.0)) });
                }
            }
        }
        let ground = match get(&top, "ground") {
            Some(Value::Text(g)) => one(g).ok_or_else(|| format!("ground: there is no net `{}`", g))?,
            _ => one(&String::from("GND")).unwrap_or(0),
        };
        let board = map(&top, "board").cloned().unwrap_or_default();
        // One figure per layer, and one per gap between two.
        let nl = layers.len();
        let mut stack = |key: &str, want: usize, usual: Vec<f64>| -> Result<Vec<f64>, String> {
            let v = numbers(&board, key);
            if v.is_empty() {
                if want > 0 && map(&top, "nets").is_some_and(|n| !n.is_empty()) {
                    notes.push(format!("no board.{}: taken as {}", key, usual.iter().map(|x| format!("{}", (x * 1e4).round() / 1e4)).collect::<Vec<_>>().join(", ")));
                }
                return Ok(usual);
            }
            if v.len() != want || v.contains(&0.0) {
                return Err(format!("board.{} needs {} numbers above 0, from the top down; it has {}", key, want, v.len()));
            }
            Ok(v)
        };
        let copper = stack("copper_mm", nl, (0..nl).map(|k| if k == 0 || k + 1 == nl { 0.035 } else { 0.0175 }).collect())?;
        let gaps = stack("gaps_mm", nl.saturating_sub(1), if nl == 4 { vec![0.2104, 1.065, 0.2104] } else { vec![1.5 / (nl.max(2) - 1) as f64; nl.saturating_sub(1)] })?;
        Ok(Extra { path: String::from(path), board, top, nets, pairs, matches, ground, copper, gaps, notes, nulls })
    }

    pub fn edge(&self) -> Option<u64> {
        num(&self.board, "edge_mm").map(nm)
    }

    pub fn hole_clearance(&self) -> Option<u64> {
        num(&self.board, "hole_clearance_mm").map(nm)
    }

    /// The hole of the last entry that fits any of the names, in nm.
    pub fn hole(&self, table: &str, names: &[&str]) -> Result<Option<f64>, String> {
        let mut out = None;
        for (key, v) in map(&self.board, table).unwrap_or(&Vec::new()) {
            let fits = names.contains(&key.as_str()) || { let p = Pattern::new(key).map_err(|e| format!("{}: board.{}: `{}`: {}", self.path, table, key, e))?; names.iter().any(|n| p.fits(n)) };
            if let (true, Value::Number(n)) = (fits, v) {
                out = Some(n * MM);
            }
        }
        Ok(out)
    }

    /// (width, clearance, priority) asked for a net.
    pub fn rules(&self, net: usize) -> (Option<u64>, Option<u64>, Option<u32>) {
        let n = &self.nets[net];
        (num(n, "width_mm").filter(|w| *w > 0.0).map(nm), num(n, "clearance_mm").map(nm), num(n, "priority").map(|p| p as u32))
    }

    /// The impedance asked for a net: ohms, and the gap to its partner if they are a pair's.
    pub fn ohms(&self, net: usize) -> Option<(f64, Option<Option<u64>>)> {
        let pair = self.pairs.iter().find(|p| p.ohms.is_some() && (p.nets.0 == net || p.nets.1 == net));
        pair.and_then(|p| p.ohms.map(|z| (z, Some(p.gap)))).or_else(|| num(&self.nets[net], "ohms").map(|z| (z, None)))
    }

    /// The layer stack for `ohms`; `planes` cover their layers, `beside` is ground poured around the tracks.
    pub fn stack(&self, names: &[String], planes: &[usize], beside: Vec<(usize, f64)>) -> Result<crate::ohms::Stack, String> {
        let er = numbers(&self.board, "er");
        if !er.is_empty() && er.len() != self.gaps.len() || er.iter().any(|e| *e < 1.0) {
            return Err(format!("board.er needs {} numbers of 1 or more, one per gap, from the top down", self.gaps.len()));
        }
        Ok(crate::ohms::Stack {
            names: names.to_vec(),
            copper: self.copper.clone(),
            er: if er.is_empty() { vec![4.4; self.gaps.len()] } else { er },
            gaps: self.gaps.clone(),
            mask: (num(&self.board, "mask_mm").unwrap_or(0.01), num(&self.board, "mask_er").unwrap_or(3.3).max(1.0)),
            planes: planes.to_vec(),
            beside,
        })
    }

    pub fn pours(&self, net: usize) -> Vec<String> {
        texts(&self.nets[net], "pours")
    }

    pub fn loop_pads(&self, net: usize) -> Vec<String> {
        map(&self.nets[net], "switch").map(|s| texts(s, "at")).unwrap_or_default()
    }

    /// What is still open, in a line or two.
    pub fn unfilled(&self) -> Option<String> {
        if self.nulls.is_empty() {
            return None;
        }
        let more = if self.nulls.len() > 6 { format!(", and {} more", self.nulls.len() - 6) } else { String::new() };
        Some(format!("{} values are still null: {}{}", self.nulls.len(), self.nulls.iter().take(6).cloned().collect::<Vec<_>>().join(", "), more))
    }
}

// ---- From the circuit's needs to instructions for the router

/// A pad as the formulas need it: name, position in mm, its smaller side in mm.
pub struct Pad {
    pub name: String,
    pub at: (f64, f64),
    pub small: f64,
}

#[derive(Default, Clone)]
pub struct Need {
    /// Track width to start with, nm; 0 for the class's.
    pub start: u64,
    pub want: Vec<u64>,
    pub price: Vec<u64>,
    /// (short, loud, soft, vias) as in the board file's `elec` line.
    pub elec: Option<(u64, u64, u64, u64)>,
}

pub struct Needs {
    pub nets: Vec<Need>,
    pub height: Vec<u64>,
    pub near: Vec<(usize, usize, u64)>,
}

/// IPC-2221, I = k ΔT^0.44 A^0.725 with A in square mils: the width in mm.
fn width_for(amps: f64, copper: f64, outer: bool, rise: f64) -> f64 {
    let k = if outer { 0.048 } else { 0.024 };
    let area = (amps / (k * rise.powf(0.44))).powf(1.0 / 0.725);
    area / (copper / 0.0254) * 0.0254
}

impl Extra {
    /// `pads[n]` are net n's; `planes` the layers that ground covers. The same rules as the KiCad
    /// bridge's `electrical_needs`.
    pub fn needs(&mut self, pads: &[Vec<Pad>], planes: &[usize], names: &[String], layers: &[String]) -> Needs {
        let nl = self.copper.len();
        let t = self.copper.clone();
        let outer = |k: usize| k == 0 || k + 1 == nl;
        let mut z = vec![0.0];
        for k in 0..nl - 1 {
            z.push(z[k] + self.gaps[k] + (t[k] + t[k + 1]) / 2.0);
        }
        let inner: Vec<usize> = planes.iter().copied().filter(|k| !outer(*k)).collect();
        let height: Vec<f64> = (0..nl).map(|k| {
            let least = |v: Vec<f64>| v.into_iter().fold(f64::MAX, f64::min);
            let gap = |q: &usize| (z[k] - z[*q]).abs();
            let up = least(inner.iter().filter(|q| **q < k).map(gap).collect());
            let down = least(inner.iter().filter(|q| **q > k).map(gap).collect());
            let inv: f64 = [up, down].iter().filter(|h| **h < f64::MAX).map(|h| 1.0 / h).sum();
            if inv > 0.0 { 1.0 / inv } else { 2.0 * z[nl - 1].max(0.1) }
        }).collect();
        let near = (0..nl - 1).map(|k| (k, k + 1, ((z[k + 1] - z[k]) * MM) as u64)).collect();
        let rho = 1.72e-5; // ohm mm
        let rise = num(&self.top, "heat_k").unwrap_or(10.0);
        let mut nets = vec![Need::default(); self.nets.len()];
        let mut notes = Vec::new();
        for n in 1..self.nets.len() {
            let s = &self.nets[n];
            if n == self.ground || pads[n].len() < 2 || s.is_empty() {
                continue;
            }
            let name = &names[n - 1];
            let ps = &pads[n];
            let mut cost = vec![100u64; nl];
            for (l, v) in map(s, "layers").unwrap_or(&Vec::new()) {
                if let (Some(k), Value::Number(v)) = (layers.iter().position(|x| x == l), v) {
                    cost[k] = *v as u64;
                }
            }
            let (own, mut vias) = (cost.clone(), 1);
            let mut electric = false;
            if let Some(c) = map(s, "current") {
                let known = |p: &String| {
                    let k = ps.iter().any(|q| q.name == *p);
                    (!k).then(|| format!("{}: it has no pin {}", name, p))
                };
                let from = texts(c, "from");
                let to: Vec<(String, f64)> = match get(c, "to") {
                    Some(Value::Map(m)) => m.iter().filter_map(|(p, w)| if let Value::Number(w) = w { Some((p.clone(), *w)) } else { None }).collect(),
                    Some(Value::List(_)) => texts(c, "to").into_iter().map(|p| (p, 1.0)).collect(),
                    _ => Vec::new(),
                };
                notes.extend(from.iter().chain(to.iter().map(|x| &x.0)).filter_map(known));
                // No loads named: every other pad takes the same.
                let share = |p: &Pad| if to.is_empty() { (!from.contains(&p.name)).then_some(1.0) } else { to.iter().find(|x| x.0 == p.name).map(|x| x.1) };
                let src: Vec<&Pad> = ps.iter().filter(|p| from.contains(&p.name)).collect();
                let dst: Vec<(&Pad, f64)> = ps.iter().filter_map(|p| share(p).map(|w| (p, w))).collect();
                let total: f64 = dst.iter().map(|x| x.1).sum();
                match num(c, "avg") {
                    Some(avg) if !src.is_empty() && total > 0.0 => {
                        electric = true;
                        let peak = num(c, "max").unwrap_or(avg);
                        let far = |q: &Pad| src.iter().map(|a| (q.at.0 - a.at.0).abs() + (q.at.1 - a.at.1).abs()).fold(f64::MAX, f64::min);
                        // Current times distance, as if each load had its own track; the farthest as the run.
                        let each: Vec<f64> = dst.iter().map(|(q, w)| far(q) * peak * w / total).collect();
                        let most = each.iter().copied().fold(0.0, f64::max);
                        let moment = most + if dst.len() > 1 { 0.5 * each.iter().sum::<f64>() } else { 0.0 };
                        let part = if dst.len() > 1 { avg * dst.iter().map(|x| x.1).fold(0.0, f64::max) / total } else { avg };
                        let w: Vec<f64> = (0..nl).map(|k| {
                            let heat = width_for(avg, t[k], outer(k), 0.6 * rise);
                            let drop = num(c, "drop_mv").map_or(0.0, |d| rho * moment / (t[k] * 0.6 * d * 1e-3));
                            heat.max(drop).min(5.0)
                        }).collect();
                        let small = ps.iter().map(|p| p.small).fold(f64::MAX, f64::min);
                        nets[n].want = w.iter().map(|x| (x * 1000.0) as u64 * 1000).collect();
                        nets[n].start = (w[0].min(0.9 * small).min(0.8) / 0.05) as u64 * 50_000;
                        let thick = t.iter().copied().fold(0.0, f64::max);
                        for k in 0..nl {
                            cost[k] = cost[k] * ((100.0 * thick / t[k]) as u64).min(300) / 100;
                        }
                        let barrel = std::f64::consts::PI * (0.3 + 0.02) * 0.02 * 1550.0031; // square mils of a 0.3 mm via's plating
                        let one = 0.024 * (0.6 * rise).powf(0.44) * barrel.powf(0.725);
                        vias = ((part.max(0.8 * avg) / one).ceil() as u64).clamp(1, 6);
                    }
                    Some(_) => notes.push(format!("{}: its current counts only with `from`, the pins it comes from{}", name, if from.is_empty() { "" } else { ", and loads" })),
                    None if !c.is_empty() => notes.push(format!("{}: its current has no `avg` yet", name)),
                    None => {}
                }
            }
            let (mut loud, mut soft) = (0, 0);
            if let Some(w) = map(s, "switch") {
                let volts = num(w, "dv").unwrap_or(0.0) + if texts(w, "at").is_empty() { 4.0 * num(w, "di").unwrap_or(0.0) } else { 0.0 };
                match num(w, "tr") {
                    Some(tr) => loud = ((35.0 * (volts / tr * 1e-9).sqrt()) as u64).min(100),
                    None if !w.is_empty() => notes.push(format!("{}: its switching has no `tr` yet, the time of an edge", name)),
                    None => {}
                }
            }
            if let Some(mv) = num(s, "noise_mv") {
                let (r, cap) = (num(s, "z").unwrap_or(50.0), num(s, "c").unwrap_or(1e-11));
                let kept = 1.0 - (-25e-9 / (r * cap)).exp();
                soft = ((5.5 * (kept * (r / 1000.0).clamp(0.2, 5.0) * 1000.0 / mv).sqrt()) as u64).min(100);
                if soft < 5 {
                    soft = 0;
                }
            }
            let fast = get(s, "fast") == Some(&Value::Flag(true));
            if (fast || soft > 0 || loud > 0) && !inner.is_empty() {
                for k in 0..nl {
                    // Ground in the track's own layer is beside it, not under it.
                    if !planes.iter().any(|q| q.abs_diff(k) == 1) {
                        cost[k] *= if fast { 3 } else { 2 };
                    }
                }
            }
            let short = if num(s, "nh").is_some() { 60 } else if soft >= 20 { 40 } else if loud >= 30 { 30 } else { 0 };
            if electric || fast || loud > 0 || soft > 0 || short > 0 {
                nets[n].elec = Some((short, loud, soft, vias));
            }
            if electric || cost != own || own.iter().any(|c| *c != 100) {
                nets[n].price = cost;
            }
        }
        self.notes.extend(notes);
        Needs { nets, height: height.iter().map(|h| (h * MM) as u64).collect(), near }
    }
}

// ---- The empty form

/// What the form says about a board.
pub struct Facts {
    pub board: String,
    pub layers: Vec<String>,
    /// For each net but ground: name, pins, whether a plane joins it.
    pub nets: Vec<(String, Vec<String>, bool)>,
    pub ground: Option<String>,
    /// Padstacks of drilled pads and of vias: name, size in mm; for a via also the hole that was guessed.
    pub pads: Vec<(String, f64)>,
    pub vias: Vec<(String, f64, f64)>,
    pub pairs: Vec<(String, String)>,
}

fn json(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// What a net's name hints at: 1 power, 2 switching, 3 sensitive, 4 fast, 0 nothing.
fn guess(name: &str, planed: bool) -> usize {
    let u = name.rsplit('/').next().unwrap_or(name).to_ascii_uppercase();
    // Nets that a program named after a pin say nothing.
    if u.starts_with("NET-(") || u.starts_with("N$") || u.starts_with("UNCONNECTED") {
        return if planed { 1 } else { 0 };
    }
    let words: Vec<&str> = u.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // The word itself, without its number (VDD2), or without its phase too (GHA, SW1B).
    let stem = |w: &str, all: &[&str]| {
        let bare = |w: &str| String::from(w.trim_end_matches(|c: char| c.is_ascii_digit()));
        all.contains(&w) || all.contains(&bare(w).as_str()) || w.strip_suffix(['A', 'B', 'C', 'U', 'V', 'W']).is_some_and(|x| x.len() > 1 && all.contains(&bare(x).as_str()))
    };
    let any = |all: &[&str]| words.iter().any(|w| stem(w, all));
    let volts = |w: &str| w.len() > 1 && w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('V') && w.chars().all(|c| c.is_ascii_digit() || c == 'V');
    // EN_3V3 and PG_3V3 are about a supply, they aren't one.
    if ["EN", "NEN", "PG", "PGOOD"].contains(&words.first().copied().unwrap_or("")) || words.last() == Some(&"EN") {
        return 0;
    }
    if any(&["SDA", "SCL"]) {
        return 4;
    }
    if any(&["SENSE", "SNS", "ISNS", "VSNS", "ISENSE", "VSENSE", "FB", "VREF", "REF", "ADC", "DAC", "AIN", "NTC", "TEMP", "COMP", "DET", "DIV", "AMP", "OC", "OSC", "XTAL", "XIN", "XOUT", "XI", "XO", "CSP", "CSN", "SP", "SN"])
        || words.len() > 1 && ["I", "V", "T"].contains(&words[0])
    {
        3
    } else if any(&["SW", "SH", "LX", "BST", "BOOT", "GH", "GL", "HG", "LG", "GATE", "PHASE", "PWM"]) {
        2
    } else if planed || u.starts_with('+') || words.iter().any(|w| volts(w)) || any(&["VCC", "VDD", "VBUS", "VBAT", "VIN", "VOUT", "VSYS", "AVDD", "DVDD", "AVCC", "VM", "VMOT", "PWR", "VSUP", "BAT", "BATT"]) {
        1
    } else if any(&["CLK", "SCK", "SCLK", "MCLK", "BCLK", "SWCLK", "SWDIO", "SDA", "SCL", "MOSI", "MISO", "SDI", "SDO", "CS", "DP", "DM", "DQ", "DQS", "CANH", "CANL", "TX", "RX", "TXD", "RXD", "ETH", "MDI", "SD", "QSPI", "SPI", "HDMI", "LVDS"]) {
        4
    } else {
        0
    }
}

pub fn form(f: &Facts) -> String {
    let nl = f.layers.len();
    let nulls = |n: usize| vec!["null"; n].join(", ");
    let mut s = String::from("{\n");
    let _ = writeln!(s, "// What the Specctra file of {} can't say. How to fill this in: docs/EXTRA.md", f.board);
    s.push_str("// null means \"not known yet\" and changes nothing, so fill in what you know and leave the rest.\n");
    s.push_str("// Lines that start with // are comments. Write \"about\": \"...\" anywhere to say where a figure comes from.\n");
    let _ = writeln!(s, "// Check it with:  swiftroute import BOARD.dsn --extra THIS_FILE\n");
    s.push_str("\"board\": {\n  // Your board house's rules: copper to the board's edge, and hole to hole.\n");
    s.push_str("  \"edge_mm\": null,\n  \"hole_clearance_mm\": null,\n");
    let _ = writeln!(s, "  // From the top down: {}.\n  // Copper thickness of each (1 oz is 0.035, half an ounce 0.0175), then the insulation between each two.", f.layers.join(", "));
    let _ = writeln!(s, "  \"copper_mm\": [{}],\n  \"gaps_mm\": [{}],", nulls(nl), nulls(nl.saturating_sub(1)));
    let _ = writeln!(s, "  // Only for impedance: the insulation's permittivity (FR4: about 4.4), per gap.\n  \"er\": [{}],", nulls(nl.saturating_sub(1)));
    s.push_str("  // Holes. Until you say, a pad's hole is taken to be as wide as its pad, which is safe but wastes room.\n  // A key is a padstack, a pin such as \"J1.2\", or a pattern.\n");
    let table = |s: &mut String, key: &str, rows: Vec<(String, String)>, last: bool| {
        let _ = write!(s, "  \"{}\": {{", key);
        for (k, (name, about)) in rows.iter().enumerate() {
            let _ = write!(s, "\n    // {}\n    {}: null{}", about, json(name), if k + 1 < rows.len() { "," } else { "\n  " });
        }
        s.push_str(if last { "}\n" } else { "},\n" });
    };
    table(&mut s, "pad_holes_mm", f.pads.iter().map(|p| (p.0.clone(), format!("the pad is {:.3} mm", p.1))).collect(), false);
    table(&mut s, "via_holes_mm", f.vias.iter().map(|v| (v.0.clone(), format!("the via is {:.3} mm; its hole is taken as {:.3}", v.1, v.2))).collect(), true);
    s.push_str("},\n\n// The net that returns the current. Its planes shield the others.\n");
    let _ = writeln!(s, "\"ground\": {},\n// Warming allowed in tracks and in vias, in kelvin.\n\"heat_k\": 10, \"via_k\": 10,\n", f.ground.as_ref().map_or(String::from("null"), |g| json(g)));
    s.push_str("// Sorted by a guess from the names alone. Move, remove and add as the circuit says: a net's entry may\n// hold the keys of several groups, and its name may be a pattern, \"SW_[ABC]\". Each net's pins stand above it.\n\"nets\": {");
    let groups = [
        ("Supplies: `avg` (rms) and `max` amperes, `from` the pins it comes from, `to` the loads with their\n  // shares (null: all other pins alike), `drop_mv` the loss allowed at `max`. Give one above about 0.3 A.",
         "\"current\": {\"avg\": null, \"max\": null, \"from\": null, \"to\": null, \"drop_mv\": null}"),
        ("Switching: `dv` volts and `di` amperes change within `tr` seconds (25 ns is 25e-9).",
         "\"switch\": {\"dv\": null, \"di\": null, \"tr\": null}"),
        ("Sensitive: `noise_mv` it stands, `z` ohms of its source, `c` farads on it.",
         "\"noise_mv\": null, \"z\": null, \"c\": null"),
        ("Fast: true keeps it over ground, for at most `bare_mm` without.",
         "\"fast\": null, \"bare_mm\": null"),
    ];
    let of = |g: usize| f.nets.iter().filter(move |n| n.1.len() > 1 && guess(&n.0, n.2) == g);
    let mut left: usize = (1..5).map(|g| of(g).count()).sum();
    for (k, (about, body)) in groups.iter().enumerate() {
        let _ = write!(s, "{}\n  // {}{}", if k == 0 { "" } else { "\n" }, about, if of(k + 1).next().is_none() { "\n  // (no net's name suggests one)" } else { "" });
        for n in of(k + 1) {
            left -= 1;
            let _ = write!(s, "\n  // {}{}\n  {}: {{{}}}{}", if n.2 { "poured; " } else { "" }, pins(&n.1), json(&n.0), body, if left > 0 { "," } else { "" });
        }
    }
    let rest: Vec<&str> = of(0).map(|n| n.0.as_str()).collect();
    if !rest.is_empty() {
        s.push_str("\n\n  // Nothing to go by in these names. Most need no entry:");
        for c in rest.chunks(12) {
            let _ = write!(s, "\n  //   {}", c.join("  "));
        }
    }
    s.push_str("\n},\n\n// Differential pairs. With `gap_mm` they are routed side by side, and with `ohms` (USB: 90) at the width for it;\n// `mismatch_mm` is how far lengths may differ. A single track's impedance is `\"ohms\": 50` in its net's entry.\n\"pairs\": [");
    for (k, p) in f.pairs.iter().enumerate() {
        let _ = write!(s, "{}\n  {{\"nets\": [{}, {}], \"gap_mm\": null, \"ohms\": null, \"mismatch_mm\": null}}", if k == 0 { "" } else { "," }, json(&p.0), json(&p.1));
    }
    s.push_str(if f.pairs.is_empty() { "],\n" } else { "\n],\n" });
    s.push_str("\n// Nets of equal length, for instance:  {\"name\": \"bus\", \"nets\": [\"D[0-7]\"], \"tolerance_mm\": 0.5}\n\"match\": []\n}\n");
    s
}

/// The pins of a net, chips and connectors first: a net's source is rarely a capacitor.
fn pins(all: &[String]) -> String {
    let mut all = all.to_vec();
    all.sort_by_key(|p| p.starts_with(['C', 'R']) && p[1..].starts_with(|c: char| c.is_ascii_digit()));
    let shown = all.iter().take(24).cloned().collect::<Vec<_>>().join(" ");
    if all.len() > 24 { format!("{} and {} more", shown, all.len() - 24) } else { shown }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_cover_whole_names() {
        for (p, yes, no) in [
            ("SW_[ABC]", vec!["SW_A", "SW_C"], vec!["SW_D", "SW_AB", "XSW_A"]),
            ("GH[ABC](_G)?", vec!["GHA", "GHB_G"], vec!["GHA_", "GHA_GG"]),
            ("SP[ABC]|SN[ABC]", vec!["SPA", "SNC"], vec!["SPAX", "SP"]),
            ("\\+3V3", vec!["+3V3"], vec!["3V3", "33V3"]),
            ("SPI_.*", vec!["SPI_", "SPI_CLK"], vec!["SPI"]),
            ("D\\d{1,2}", vec!["D0", "D15"], vec!["D", "D123", "Dx"]),
            ("(a*)*b", vec!["b", "aaab"], vec!["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaac"]),
            ("A{slash}B", vec!["A{slash}B"], vec!["AB"]),
            ("[^_]+", vec!["AB"], vec!["A_B", ""]),
            ("A{2}", vec!["AA"], vec!["A", "AAA"]),
            ("A{1}B", vec!["AB"], vec!["AAB", "A}B"]),
        ] {
            let r = Pattern::new(p).unwrap();
            yes.iter().for_each(|n| assert!(r.fits(n), "{} should fit {}", p, n));
            no.iter().for_each(|n| assert!(!r.fits(n), "{} shouldn't fit {}", p, n));
        }
        for p in ["+3V3", "(A", "A)", "[A", "^A", "A\\", "(?=A)", "A**", "\\b"] {
            assert!(Pattern::new(p).is_err(), "{}", p);
        }
    }

    #[test]
    fn names_give_a_first_sorting() {
        for (name, group) in [("+3V3", 1), ("VCC_1V8", 1), ("/power/VBAT", 1), ("USB_VBUS", 1), ("EN_0V9", 0), ("PG_1V8", 0), ("SW_A", 2), ("GHA", 2), ("BST_U11", 2),
            ("I_A", 3), ("FB_U12", 3), ("VBUS_DET", 3), ("SPI_CLK", 4), ("PWR_SDA", 4), ("USB_DP", 4), ("LED", 0), ("Net-(U1-VDD)", 0), ("", 0)] {
            assert_eq!(guess(name, false), group, "{}", name);
        }
        assert_eq!(guess("LED", true), 1, "a net with a plane is a supply as a rule");
    }

    #[test]
    fn json_with_comments_and_errors_by_line() {
        let v = parse(b"{\n// a comment, with \"quotes\"\n\"a\": [1, -2.5e-9, \"x//y\\u00e5\"], \"b\": {\"c\": null}\n}\n").unwrap();
        assert_eq!(v, Value::Map(vec![
            (String::from("a"), Value::List(vec![Value::Number(1.0), Value::Number(-2.5e-9), Value::Text(String::from("x//y\u{e5}"))])),
            (String::from("b"), Value::Map(vec![(String::from("c"), Value::Null)])),
        ]));
        for (src, line) in [("{\n\"a\": 1,\n}", 3), ("{\"a\": 1 \"b\": 2}", 1), ("{\n\"a\": tru}", 2), ("{\"a\": 1, \"a\": 2}", 1), ("{\"a\": 1}\nx", 2), ("{\"a", 1), ("", 1), ("{\"a\": NaN}", 1), ("{\"a\": \"\\+\"}", 1)] {
            let e = parse(src.as_bytes()).unwrap_err();
            assert!(e.starts_with(&format!("line {}:", line)), "{:?}: {}", src, e);
        }
        assert!(parse("[".repeat(100_000).as_bytes()).is_err());
    }
}
