//! Specctra DSN in, SES out: the files that most PCB programs exchange with a router.
//!
//! `import` turns a `.dsn` into a `.wb` board and a `.wb.map` that remembers what the way back
//! needs: names, units, via padstacks, placement and kept copper. `session` turns routes into a
//! `.ses`. The router and the checker see only the `.wb`, as with the KiCad bridge.
//!
//! DSN has y up; SwiftRoute has y down. Geometry is worked out in nm as f64 and rounded outwards for
//! copper that must be kept clear of, inwards for copper that a track may land on.

use crate::extra::{self, Extra};
use crate::text;
use std::collections::HashMap;
use std::fmt::Write;
use swiftroute_check::{Item, DRILL, VIA};

// ---- The file: words and nested lists

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Word(String),
    List(Vec<Node>),
}

impl Node {
    fn word(&self) -> Option<&str> {
        match self {
            Node::Word(w) => Some(w),
            Node::List(_) => None,
        }
    }

    fn kids(&self) -> &[Node] {
        match self {
            Node::Word(_) => &[],
            Node::List(v) => v,
        }
    }

    fn is(&self, name: &str) -> bool {
        self.kids().first().and_then(|n| n.word()).is_some_and(|w| w.eq_ignore_ascii_case(name))
    }

    /// The first list of this name inside this one.
    fn get(&self, name: &str) -> Option<&Node> {
        self.kids().iter().find(|n| n.is(name))
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.kids().iter().filter(move |n| n.is(name))
    }

    /// The words after the name.
    fn words(&self) -> Vec<&str> {
        self.kids().iter().skip(1).filter_map(|n| n.word()).collect()
    }

    fn at(&self, k: usize) -> Option<&str> {
        self.kids().get(k).and_then(|n| n.word())
    }

    fn need(&self, k: usize) -> Result<&str, String> {
        self.at(k).ok_or_else(|| format!("`({} ...` lacks a field", self.at(0).unwrap_or("?")))
    }

    fn number(&self, k: usize) -> Result<f64, String> {
        number(self.need(k)?)
    }

    /// The numbers after the first `skip` fields, stopping at the first list.
    fn numbers(&self, skip: usize) -> Result<Vec<f64>, String> {
        self.kids().iter().skip(skip).map_while(|n| n.word()).map(number).collect()
    }
}

fn number(w: &str) -> Result<f64, String> {
    match w.parse::<f64>() {
        Ok(v) if v.is_finite() && v.abs() < 1e12 => Ok(v),
        _ => Err(format!("expected a number, found `{}`", w)),
    }
}

fn parse(src: &str) -> Result<Node, String> {
    let c: Vec<char> = src.chars().collect();
    let mut quote = Some('"');
    let mut open: Vec<Vec<Node>> = vec![Vec::new()];
    let (mut k, mut line) = (0, 1);
    while k < c.len() {
        let ch = c[k];
        if ch == '\n' {
            line += 1;
        }
        if ch.is_whitespace() {
            k += 1;
        } else if ch == '(' {
            open.push(Vec::new());
            k += 1;
        } else if ch == ')' {
            if open.len() == 1 {
                // KiCad and others may leave stray text after the end; a stray `)` is harmless.
                k += 1;
                continue;
            }
            let done = open.pop().unwrap_or_default();
            if let Some(up) = open.last_mut() {
                up.push(Node::List(done));
            }
            k += 1;
        } else {
            let mut w = String::new();
            let declares = open.last().is_some_and(|v| v.len() == 1 && v[0].word().is_some_and(|w| w.eq_ignore_ascii_case("string_quote")));
            if declares {
                // `(string_quote ")`: the next character, whatever it is.
                quote = Some(ch);
                w.push(ch);
                k += 1;
            }
            while !declares && k < c.len() && !c[k].is_whitespace() && c[k] != '(' && c[k] != ')' {
                if Some(c[k]) == quote {
                    let from = line;
                    k += 1;
                    while k < c.len() && Some(c[k]) != quote {
                        if c[k] == '\n' {
                            line += 1;
                        }
                        w.push(c[k]);
                        k += 1;
                    }
                    if k == c.len() {
                        return Err(format!("line {}: a quoted name never ends", from));
                    }
                    k += 1;
                } else {
                    w.push(c[k]);
                    k += 1;
                }
            }
            if let Some(v) = open.last_mut() {
                v.push(Node::Word(w));
            }
        }
    }
    if open.len() != 1 {
        return Err(format!("line {}: the file ends inside a list; is it cut off?", line));
    }
    open.remove(0).into_iter().find(|n| matches!(n, Node::List(_))).ok_or_else(|| String::from("no list found"))
}

/// A name as DSN writes it: quoted when it needs to be.
fn quoted(w: &str, quote: char) -> String {
    let plain = !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "_.+-*/$&~!%:<>=?@^|,#".contains(c)) && !w.contains(quote);
    if plain { String::from(w) } else { format!("{}{}{}", quote, w, quote) }
}

fn show(n: &Node, quote: char, out: &mut String) {
    match n {
        Node::Word(w) if w.len() == 1 && w.starts_with(quote) => out.push(quote),
        Node::Word(w) => out.push_str(&quoted(w, quote)),
        Node::List(v) => {
            out.push('(');
            for (k, x) in v.iter().enumerate() {
                if k > 0 {
                    out.push(' ');
                }
                show(x, quote, out);
            }
            out.push(')');
        }
    }
}

fn unit_nm(name: &str) -> Result<f64, String> {
    match name.to_ascii_lowercase().as_str() {
        "um" => Ok(1_000.0),
        "mm" => Ok(1_000_000.0),
        "cm" => Ok(10_000_000.0),
        "mil" => Ok(25_400.0),
        "inch" | "in" => Ok(25_400_000.0),
        other => Err(format!("unknown unit `{}`", other)),
    }
}

/// The unit of a section: its own if it names one.
fn unit_of(n: &Node, outer: f64) -> Result<f64, String> {
    match n.get("unit").or_else(|| n.get("resolution")) {
        Some(u) => unit_nm(u.need(1)?),
        None => Ok(outer),
    }
}

// ---- Geometry

type P = (f64, f64);

/// Copper of one shape on some layers, in nm.
#[derive(Clone)]
enum Shape {
    Disc(P, f64),
    /// A line drawn with a round pen of this radius.
    Line(Vec<P>, f64),
    /// Outlines, inside by the even-odd rule, grown by a radius.
    Area(Vec<Vec<P>>, f64),
}

impl Shape {
    fn map(&self, f: &dyn Fn(P) -> P) -> Shape {
        match self {
            Shape::Disc(c, r) => Shape::Disc(f(*c), *r),
            Shape::Line(v, r) => Shape::Line(v.iter().map(|p| f(*p)).collect(), *r),
            Shape::Area(v, r) => Shape::Area(v.iter().map(|o| o.iter().map(|p| f(*p)).collect()).collect(), *r),
        }
    }

    fn bounds(&self) -> (f64, f64, f64, f64) {
        let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        let mut add = |p: P, r: f64| b = (b.0.min(p.0 - r), b.1.min(p.1 - r), b.2.max(p.0 + r), b.3.max(p.1 + r));
        match self {
            Shape::Disc(c, r) => add(*c, *r),
            Shape::Line(v, r) => v.iter().for_each(|p| add(*p, *r)),
            Shape::Area(v, r) => v.iter().flatten().for_each(|p| add(*p, *r)),
        }
        b
    }
}

/// A box grown by `r`, in nm from the board's corner.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Block {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    r: f64,
}

/// Rows of a shape between consecutive corners: in each, its sides are straight. `outer` boxes
/// cover it, `inner` boxes lie inside it.
fn rows(outlines: &[Vec<P>], step: f64) -> (Vec<Block>, Vec<Block>) {
    let mut ys: Vec<f64> = outlines.iter().flatten().map(|p| p.1).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    let mut edges = Vec::new();
    for o in outlines {
        for k in 0..o.len() {
            let (a, b) = (o[k], o[(k + 1) % o.len()]);
            if (a.1 - b.1).abs() >= 0.5 {
                edges.push(if a.1 < b.1 { (a, b) } else { (b, a) });
            }
        }
    }
    edges.sort_by(|a, b| a.0.1.total_cmp(&b.0.1));
    // Each row: its height range, and the spans (outer left, outer right, inner left, inner right).
    let mut all: Vec<(f64, f64, Vec<[f64; 4]>)> = Vec::new();
    for w in ys.windows(2) {
        let cross: Vec<&(P, P)> = edges.iter().take_while(|e| e.0.1 < w[1] - 0.5).filter(|e| e.1.1 > w[0] + 0.5).collect();
        let slanted = cross.iter().any(|e| (e.0.0 - e.1.0).abs() > 0.5);
        let n = if slanted { ((w[1] - w[0]) / step).ceil().max(1.0) as usize } else { 1 };
        for k in 0..n {
            let ya = w[0] + (w[1] - w[0]) * k as f64 / n as f64;
            let yb = w[0] + (w[1] - w[0]) * (k + 1) as f64 / n as f64;
            let at = |e: &(P, P), y: f64| e.0.0 + (e.1.0 - e.0.0) * ((y - e.0.1) / (e.1.1 - e.0.1)).clamp(0.0, 1.0);
            let mut xs: Vec<(f64, f64)> = cross.iter().map(|e| (at(e, ya), at(e, yb))).collect();
            xs.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
            let spans: Vec<[f64; 4]> = xs.chunks_exact(2).map(|p| [p[0].0.min(p[0].1), p[1].0.max(p[1].1), p[0].0.max(p[0].1), p[1].0.min(p[1].1)]).collect();
            // Thin rows with as many spans become one, while it stays within a step.
            if let Some(last) = all.last_mut() {
                if yb - last.0 <= step && (last.1 - ya).abs() < 0.5 && last.2.len() == spans.len() && last.2.iter().zip(&spans).all(|(a, b)| a[0] < b[1] && b[0] < a[1]) {
                    last.1 = yb;
                    for (a, b) in last.2.iter_mut().zip(&spans) {
                        *a = [a[0].min(b[0]), a[1].max(b[1]), a[2].max(b[2]), a[3].min(b[3])];
                    }
                    continue;
                }
            }
            all.push((ya, yb, spans));
        }
    }
    let (mut outer, mut inner) = (Vec::new(), Vec::new());
    for (ya, yb, spans) in &all {
        for s in spans {
            outer.push(Block { x0: s[0], y0: *ya, x1: s[1], y1: *yb, r: 0.0 });
            if s[3] > s[2] {
                inner.push(Block { x0: s[2], y0: *ya, x1: s[3], y1: *yb, r: 0.0 });
            }
        }
    }
    (outer, inner)
}

fn area_of(o: &[P]) -> f64 {
    let mut s = 0.0;
    for k in 0..o.len() {
        let (a, b) = (o[k], o[(k + 1) % o.len()]);
        s += a.0 * b.1 - b.0 * a.1;
    }
    (s / 2.0).abs()
}

/// An outline that is a rounded rectangle along the axes, as programs draw them: with short lines
/// for the corners. One exact piece then does for the whole pad.
fn rounded_rectangle(o: &[P]) -> Option<Block> {
    let (x0, y0, x1, y1) = Shape::Area(vec![o.to_vec()], 0.0).bounds();
    let (cx, cy, hw, hh) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let near = 200.0;
    let (mut a, mut b): (f64, f64) = (0.0, 0.0);
    for p in o {
        if (p.0 - cx).abs() > hw - near {
            a = a.max((p.1 - cy).abs());
        }
        if (p.1 - cy).abs() > hh - near {
            b = b.max((p.0 - cx).abs());
        }
    }
    let r = (hh - a).min(hw - b).max(0.0);
    let inside = o.iter().all(|p| {
        let (dx, dy) = (((p.0 - cx).abs() - (hw - r)).max(0.0), ((p.1 - cy).abs() - (hh - r)).max(0.0));
        dx.hypot(dy) <= r + near
    });
    let full = 4.0 * hw * hh - (4.0 - std::f64::consts::PI) * r * r;
    (inside && area_of(o) >= 0.985 * full).then_some(Block { x0: x0 + r, y0: y0 + r, x1: x1 - r, y1: y1 - r, r })
}

/// The boxes that cover a shape, and the boxes that lie inside it.
fn blocks(s: &Shape, step: f64) -> (Vec<Block>, Vec<Block>) {
    match s {
        Shape::Disc(c, r) => {
            let b = vec![Block { x0: c.0, y0: c.1, x1: c.0, y1: c.1, r: *r }];
            (b.clone(), b)
        }
        Shape::Line(v, r) => {
            let (mut outer, mut inner) = (Vec::new(), Vec::new());
            for w in v.windows(2) {
                let (a, b) = (w[0], w[1]);
                let straight = (a.0 - b.0).abs() < 0.5 || (a.1 - b.1).abs() < 0.5;
                let long = (a.0 - b.0).hypot(a.1 - b.1);
                let n = if straight { 1 } else { (long / step.min(r.max(20_000.0))).ceil().max(1.0) as usize };
                let at = |k: usize| (a.0 + (b.0 - a.0) * k as f64 / n as f64, a.1 + (b.1 - a.1) * k as f64 / n as f64);
                for k in 0..n {
                    let (p, q) = (at(k), at(k + 1));
                    outer.push(Block { x0: p.0.min(q.0), y0: p.1.min(q.1), x1: p.0.max(q.0), y1: p.1.max(q.1), r: *r });
                    if !straight {
                        inner.push(Block { x0: p.0, y0: p.1, x1: p.0, y1: p.1, r: *r });
                        inner.push(Block { x0: q.0, y0: q.1, x1: q.0, y1: q.1, r: *r });
                    }
                }
                if straight {
                    inner.push(outer[outer.len() - 1]);
                }
            }
            if v.len() == 1 {
                return blocks(&Shape::Disc(v[0], *r), step);
            }
            (outer, inner)
        }
        Shape::Area(v, grow) => {
            if v.len() == 1 {
                if let Some(b) = rounded_rectangle(&v[0]) {
                    let b = Block { r: b.r + grow, ..b };
                    return (vec![b], vec![b]);
                }
            }
            let (mut outer, mut inner) = rows(v, step);
            outer.iter_mut().chain(inner.iter_mut()).for_each(|b| b.r = *grow);
            (outer, inner)
        }
    }
}

/// A box as the checker's piece: rounded outwards, or inwards. None if it lies off the board's box.
fn piece(b: &Block, out: bool, net: u32, layers: u32, clr: u64) -> Option<Item> {
    let (lo, hi) = if out { (f64::floor as fn(f64) -> f64, f64::ceil as fn(f64) -> f64) } else { (f64::ceil as fn(f64) -> f64, f64::floor as fn(f64) -> f64) };
    // Round off what is only the noise of f64 first.
    let n = |v: f64| (v * 64.0).round() / 64.0;
    // The rows of one pad must touch, so along y even an inner box is rounded outwards, by 1 nm at most.
    let (x0, y0, x1, y1) = (lo(n(b.x0)).max(0.0) as i64, n(b.y0).floor().max(0.0) as i64, hi(n(b.x1)) as i64, n(b.y1).ceil() as i64);
    if x1 < x0 || y1 < y0 {
        return None;
    }
    let extra = if out { 1 } else { 0 };
    Some(Item {
        net,
        layers,
        x: ((x0 + x1) / 2) as u64,
        y: ((y0 + y1) / 2) as u64,
        hw: ((x1 - x0 + extra) / 2) as u64,
        hh: ((y1 - y0 + 1) / 2) as u64,
        r: if out { hi(n(b.r)) } else { lo(n(b.r)).min(n(b.r)) }.max(0.0) as u64,
        clr,
    })
}

/// `(circle L D [X Y])`, `(rect L X0 Y0 X1 Y1)`, `(path L W X Y ...)`, `(polygon L W X Y ...)`:
/// the layer's name and the shape.
fn shape(n: &Node, unit: f64) -> Result<Option<(String, Shape)>, String> {
    let kind = n.need(0)?.to_ascii_lowercase();
    let known = ["circle", "rect", "path", "polyline_path", "polygon", "qarc"];
    if !known.contains(&kind.as_str()) {
        return Ok(None);
    }
    let layer = String::from(n.need(1)?);
    let v: Vec<f64> = n.numbers(2)?.iter().map(|x| x * unit).collect();
    let points = |v: &[f64]| -> Vec<P> { v.chunks_exact(2).map(|p| (p[0], p[1])).collect() };
    let few = || Err(format!("`({} {} ...` has too few numbers", kind, layer));
    let s = match kind.as_str() {
        "circle" => {
            if v.is_empty() {
                return few();
            }
            Shape::Disc(if v.len() >= 3 { (v[1], v[2]) } else { (0.0, 0.0) }, v[0] / 2.0)
        }
        "rect" => {
            if v.len() < 4 {
                return few();
            }
            Shape::Area(vec![vec![(v[0], v[1]), (v[2], v[1]), (v[2], v[3]), (v[0], v[3])]], 0.0)
        }
        "polygon" => {
            if v.len() < 7 {
                return few();
            }
            Shape::Area(vec![points(&v[1..])], v[0] / 2.0)
        }
        "qarc" => {
            // A quarter circle from start to end about a centre.
            if v.len() < 7 {
                return few();
            }
            let (a, b, c) = ((v[1], v[2]), (v[3], v[4]), (v[5], v[6]));
            let r = (a.0 - c.0).hypot(a.1 - c.1);
            let from = (a.1 - c.1).atan2(a.0 - c.0);
            let mut turn = (b.1 - c.1).atan2(b.0 - c.0) - from;
            if turn > std::f64::consts::PI {
                turn -= 2.0 * std::f64::consts::PI;
            } else if turn < -std::f64::consts::PI {
                turn += 2.0 * std::f64::consts::PI;
            }
            Shape::Line((0..=16).map(|k| from + turn * k as f64 / 16.0).map(|t| (c.0 + r * t.cos(), c.1 + r * t.sin())).collect(), v[0] / 2.0)
        }
        _ => {
            if v.len() < 3 {
                return few();
            }
            Shape::Line(points(&v[1..]), v[0] / 2.0)
        }
    };
    Ok(Some((layer, s)))
}

/// A turn by `deg`, exact at right angles.
fn turned(p: P, deg: f64) -> P {
    let d = deg.rem_euclid(360.0);
    let (s, c) = if d == 0.0 {
        (0.0, 1.0)
    } else if d == 90.0 {
        (1.0, 0.0)
    } else if d == 180.0 {
        (0.0, -1.0)
    } else if d == 270.0 {
        (-1.0, 0.0)
    } else {
        d.to_radians().sin_cos()
    };
    (p.0 * c - p.1 * s, p.0 * s + p.1 * c)
}

// ---- What the board says

struct Stack {
    /// By layer bits: the shapes there.
    shapes: Vec<(u32, Shape)>,
    absolute: bool,
    /// Size on the smallest layer that has copper, and the drill if the file tells.
    across: f64,
    drill: Option<f64>,
    node: Node,
}

#[derive(Clone)]
struct Rules {
    name: String,
    width: f64,
    clearance: f64,
    layer_width: Vec<(usize, f64)>,
    vias: Vec<String>,
    only_layers: Vec<String>,
}

/// Reads `(rule (width W) (clearance C [(type ...)]))` into `r`. A typed clearance that concerns
/// tracks or vias of different nets counts when it asks for more.
fn read_rule(n: &Node, unit: f64, r: &mut Rules) -> Result<(), String> {
    for w in n.all("width") {
        r.width = w.number(1)? * unit;
    }
    let mut extra: f64 = 0.0;
    for c in n.all("clearance").chain(n.all("clear")) {
        let v = c.number(1)? * unit;
        match c.get("type").and_then(|t| t.at(1)) {
            None => r.clearance = v,
            Some(t) => {
                let t = t.to_ascii_lowercase();
                if !t.contains("same_net") && (t.contains("wire") || t.contains("via") || t == "default_smd") {
                    extra = extra.max(v);
                }
            }
        }
    }
    r.clearance = r.clearance.max(extra);
    Ok(())
}

struct Pin {
    name: String,
    net: usize,
    /// By layer bits, on the board, in nm from its corner, y down.
    shapes: Vec<(u32, Shape)>,
    at: P,
    through: bool,
    across: f64,
    stack: String,
}

struct Plane {
    /// Asked for in the extra file: it is poured after the routing.
    later: bool,
    net: usize,
    layer: usize,
    outlines: Vec<Vec<P>>,
}

fn contains(outlines: &[Vec<P>], p: P) -> bool {
    let mut inside = false;
    for o in outlines {
        for k in 0..o.len() {
            let (a, b) = (o[k], o[(k + 1) % o.len()]);
            if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) {
                inside = !inside;
            }
        }
    }
    inside
}

/// Whether two outlines overlap or cross.
fn meet(a: &[Vec<P>], b: &[Vec<P>]) -> bool {
    let sides = |o: &[Vec<P>]| -> Vec<(P, P)> { o.iter().flat_map(|r| (0..r.len()).map(|k| (r[k], r[(k + 1) % r.len()]))).collect() };
    let side = |a: P, b: P, c: P| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let cross = |p: &(P, P), q: &(P, P)| side(p.0, p.1, q.0) * side(p.0, p.1, q.1) <= 0.0 && side(q.0, q.1, p.0) * side(q.0, q.1, p.1) <= 0.0;
    let near = |p: &(P, P), q: &(P, P)| {
        let (lo, hi) = (|a: f64, b: f64| a.min(b), |a: f64, b: f64| a.max(b));
        lo(p.0.0, p.1.0) <= hi(q.0.0, q.1.0) && lo(q.0.0, q.1.0) <= hi(p.0.0, p.1.0) && lo(p.0.1, p.1.1) <= hi(q.0.1, q.1.1) && lo(q.0.1, q.1.1) <= hi(p.0.1, p.1.1)
    };
    let t = sides(b);
    a[0].iter().any(|p| contains(b, *p)) || b[0].iter().any(|p| contains(a, *p)) || sides(a).iter().any(|p| t.iter().any(|q| near(p, q) && cross(p, q)))
}

/// A name without blanks, as the line-based files need.
fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_whitespace() { '_' } else if c == '#' { '~' } else { c }).collect();
    if s.is_empty() { String::from("_") } else { s }
}

#[derive(Clone)]
pub struct Options {
    pub keep: String,
    pub pitch: Option<u64>,
    pub edge: Option<u64>,
    pub hole_clearance: Option<u64>,
    pub copper_to_hole: Option<u64>,
    /// The narrowest track that may lead into a fine pin.
    pub neck: Option<u64>,
    /// The file with what DSN can't say (extra.rs).
    pub extra: Option<String>,
    /// Write the empty form for that file here, and no board.
    pub form: Option<String>,
    pub route_planes: bool,
    pub plane_only: Vec<String>,
    pub trust_planes: bool,
    pub thermal: bool,
    pub guard: bool,
}

impl Options {
    pub fn new() -> Options {
        Options {
            keep: String::from("pours"),
            pitch: None,
            edge: None,
            hole_clearance: None,
            copper_to_hole: None,
            neck: None,
            extra: None,
            form: None,
            route_planes: false,
            plane_only: Vec::new(),
            trust_planes: false,
            thermal: true,
            guard: true,
        }
    }

    /// Takes the option at `args[k]` and says how many words it was, or 0 if it isn't one.
    pub fn take(&mut self, args: &[String], k: usize) -> Result<usize, String> {
        let value = || args.get(k + 1).cloned().ok_or_else(|| format!("{} needs a value", args[k]));
        let length = || -> Result<u64, String> { Ok(text::parse_mm(value()?.as_bytes())?.max(0) as u64) };
        let one_of = |all: &[&str]| -> Result<String, String> {
            let v = value()?;
            if all.contains(&v.as_str()) { Ok(v) } else { Err(format!("{} is one of: {}", args[k], all.join(", "))) }
        };
        match args[k].as_str() {
            "--keep" => self.keep = one_of(&["pours", "all", "none"])?,
            "--pitch" => self.pitch = Some(length()?),
            "--edge" => self.edge = Some(length()?),
            "--hole-clearance" => self.hole_clearance = Some(length()?),
            "--copper-to-hole" => self.copper_to_hole = Some(length()?),
            "--neck" => self.neck = Some(length()?),
            "--extra" => self.extra = Some(value()?),
            "--plane-only" => self.plane_only.push(value()?),
            "--trust-zones" => self.trust_planes = one_of(&["all", "planes"])? == "planes",
            "--thermal" => self.thermal = one_of(&["pth", "none"])? == "pth",
            "--guard-pours" => self.guard = one_of(&["auto", "none"])? == "auto",
            "--route-planes" => {
                self.route_planes = true;
                return Ok(1);
            }
            _ => return Ok(0),
        }
        Ok(2)
    }
}

/// The pitch and phase that put the most pads on the grid; ties go to the coarser grid. A pad's
/// narrow side is what matters. The same rule as the KiCad bridge's.
fn choose_grid(marks: &[(usize, i64)], tight: i64, forced: Option<u64>, edge: i64, step: i64) -> (i64, i64, i64) {
    let mut sizes: Vec<i64> = match forced {
        Some(p) => vec![p as i64],
        None => (5..=tight / 5_000).map(|k| k * 5_000).chain([tight / 2 / 1000 * 1000]).filter(|c| *c >= (tight / 4).max(50_000)).collect(),
    };
    if sizes.is_empty() {
        sizes.push((tight / 2).max(20_000));
    }
    sizes.sort();
    let whole = |v: i64, m: i64| (v + m / 2).div_euclid(m) * m;
    let mut best: Option<((usize, i64), i64, [i64; 2])> = None;
    for s in sizes {
        // Every cell centre must be a number that the session file can write exactly.
        let pitch = whole(s, 2 * step).max(2 * step);
        let mut hits = 0;
        let mut phase = [0, 0];
        for axis in 0..2 {
            let mut count: HashMap<i64, usize> = HashMap::new();
            for m in marks.iter().filter(|m| m.0 == axis) {
                *count.entry(m.1.rem_euclid(pitch) / 5_000).or_default() += 1;
            }
            if let Some((k, n)) = count.iter().max_by_key(|(k, n)| (**n, -**k)) {
                hits += n;
                phase[axis] = whole(k * 5_000, step);
            }
        }
        if best.as_ref().is_none_or(|b| (hits, pitch) > b.0) {
            best = Some(((hits, pitch), pitch, phase));
        }
    }
    let (_, pitch, phase) = best.unwrap_or(((0, 0), 100_000, [0, 0]));
    (pitch, edge + (phase[0] - edge).rem_euclid(pitch), edge + (phase[1] - edge).rem_euclid(pitch))
}

/// Pairs by name, with the endings that the KiCad bridge knows.
fn pairs(names: &[String]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (k, n) in names.iter().enumerate() {
        for (p, q) in [("_P", "_N"), ("+", "-"), ("_DP", "_DN"), ("P", "N"), ("DP", "DM")] {
            if let Some(stem) = n.strip_suffix(p).filter(|s| !s.is_empty()) {
                if let Some(m) = names.iter().position(|x| x.strip_suffix(q) == Some(stem)) {
                    out.push((k, m));
                    break;
                }
            }
        }
    }
    out
}

/// Joins paths that are pieces of one outline end to end.
fn close_outlines(paths: Vec<Vec<P>>) -> Vec<Vec<P>> {
    let same = |a: P, b: P| (a.0 - b.0).abs() < 2_000.0 && (a.1 - b.1).abs() < 2_000.0;
    let mut out = Vec::new();
    let mut left = paths;
    while !left.is_empty() {
        let mut o = left.remove(0);
        while o.len() > 1 && !same(o[0], o[o.len() - 1]) {
            let end = o[o.len() - 1];
            match left.iter().position(|q| same(q[0], end) || same(q[q.len() - 1], end)) {
                Some(k) => {
                    let mut q = left.remove(k);
                    if !same(q[0], end) {
                        q.reverse();
                    }
                    o.extend(q.into_iter().skip(1));
                }
                None => break,
            }
        }
        if o.len() > 2 {
            out.push(o);
        }
    }
    out
}

/// One piece of copper that is there already.
struct Kept {
    net: usize,
    /// `seg` or `via` lines in nm, y down, absolute: for the session file. Empty if the program
    /// keeps the piece itself (locked copper isn't sent back).
    back: Vec<Node>,
    items: Vec<Item>,
    hole: Option<(u64, u64, u64)>,
}

fn w(s: impl ToString) -> Node {
    Node::Word(s.to_string())
}

pub fn import(from: &str, to: &str, o: &Options) -> Result<String, String> {
    let bytes = text::read(from)?;
    // Older programs write names in Latin-1.
    let src = String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|b| *b as char).collect());
    let pcb = parse(&src).map_err(|e| format!("{}: {}", from, e))?;
    if !pcb.is("pcb") && !pcb.is("PCB") {
        return Err(format!("`{}` is not a Specctra design file (it must start with `(pcb`)", from));
    }
    convert(&pcb, from, to, o).map_err(|e| format!("{}: {}", from, e))
}

fn convert(pcb: &Node, from: &str, to: &str, o: &Options) -> Result<String, String> {
    let mut notes: Vec<String> = Vec::new();
    let empty = Node::List(Vec::new());
    let quote = pcb.get("parser").and_then(|p| p.get("string_quote")).and_then(|q| q.at(1)).and_then(|q| q.chars().next()).unwrap_or('"');
    let (res_unit, res_n) = match pcb.get("resolution") {
        Some(r) => (String::from(r.need(1)?), r.number(2)?.max(1.0)),
        None => (String::from("inch"), 2540000.0),
    };
    let unit = match pcb.get("unit") {
        Some(u) => unit_nm(u.need(1)?)?,
        None => unit_nm(&res_unit)?,
    };
    // One step of the numbers in the session file.
    let tick = unit_nm(&res_unit)? / res_n;
    let step = (tick.round() as i64).max(1);

    // ---- Layers
    let st = pcb.get("structure").ok_or("no `(structure`")?;
    let su = unit_of(st, unit)?;
    let mut names: Vec<String> = Vec::new();
    let mut power: Vec<(usize, Vec<String>)> = Vec::new();
    let mut dirs = Vec::new();
    for l in st.all("layer") {
        let kind = l.get("type").and_then(|t| t.at(1)).unwrap_or("signal").to_ascii_lowercase();
        if kind == "jumper" {
            continue;
        }
        if kind == "power" {
            power.push((names.len(), l.get("use_net").map(|u| u.words().iter().map(|s| s.to_string()).collect()).unwrap_or_default()));
        }
        dirs.push(match l.get("direction").and_then(|d| d.at(1)).map(|d| d.to_ascii_lowercase()) {
            Some(d) if d.starts_with("hor") => "h",
            Some(d) if d.starts_with("ver") => "v",
            _ => if names.len() % 2 == 0 { "h" } else { "v" },
        });
        names.push(String::from(l.need(1)?));
    }
    let nl = names.len();
    if nl == 0 || nl > 29 {
        return Err(format!("{} copper layers; swiftroute takes 1 to 29", nl));
    }
    let every: u32 = (1 << nl) - 1;
    let bits = |name: &str| -> u32 {
        match names.iter().position(|n| n == name) {
            Some(k) => 1 << k,
            None if name.eq_ignore_ascii_case("signal") || name.eq_ignore_ascii_case("all") => every,
            None => 0,
        }
    };

    // ---- The outline. From here on: nm from its corner, y down.
    let mut rings: Vec<Vec<P>> = Vec::new();
    let mut bounds_nodes: Vec<&Node> = st.all("boundary").collect();
    if bounds_nodes.iter().any(|b| b.kids().iter().any(|n| n.at(1) == Some("pcb"))) {
        bounds_nodes.retain(|b| b.kids().iter().any(|n| n.at(1) == Some("pcb")));
    }
    for b in bounds_nodes {
        for n in b.kids().iter().skip(1) {
            if n.kids().is_empty() {
                continue;
            }
            match shape(n, su)? {
                Some((_, Shape::Line(v, _))) => rings.push(v),
                Some((_, Shape::Area(v, _))) => rings.extend(v),
                _ => {}
            }
        }
    }
    let rings = close_outlines(rings.into_iter().map(|mut r| {
        // A rectangle or polygon need not repeat its first corner.
        if r.len() > 3 && r[0] != r[r.len() - 1] && area_of(&r) > 0.0 && st.all("boundary").count() == 1 && st.get("boundary").is_some_and(|b| b.kids().len() == 2) {
            r.push(r[0]);
        }
        r
    }).collect());
    if rings.is_empty() {
        return Err(String::from("no board outline (`(boundary`)"));
    }
    let (bx0, by0, bx1, by1) = Shape::Area(rings.clone(), 0.0).bounds();
    let snap = |v: f64| (v / step as f64).floor() * step as f64;
    let (ox, oy) = (snap(bx0), snap(-by1));
    let local = move |p: P| -> P { (p.0 - ox, -p.1 - oy) };
    let (wide, high) = (bx1 - ox, -by0 - oy);
    if wide > 1.0e9 || high > 1.0e9 {
        return Err(String::from("the board is wider than 1 m; are its units right?"));
    }

    // ---- Padstacks
    let lib = pcb.get("library").unwrap_or(&empty);
    let lu = unit_of(lib, unit)?;
    let mut stacks: HashMap<&str, Stack> = HashMap::new();
    for ps in lib.all("padstack") {
        let u = unit_of(ps, lu)?;
        let mut shapes: Vec<(u32, Shape)> = Vec::new();
        let mut across = f64::MAX;
        for s in ps.all("shape") {
            for n in s.kids().iter().skip(1).filter(|n| !n.kids().is_empty()) {
                if let Some((layer, sh)) = shape(n, u)? {
                    let (x0, y0, x1, y1) = sh.bounds();
                    let b = bits(&layer);
                    if b != 0 {
                        across = across.min((x1 - x0).min(y1 - y0));
                        shapes.push((b, sh));
                    }
                }
            }
        }
        let name = ps.need(1)?;
        let drill = match ps.get("hole").and_then(|h| h.kids().iter().find(|n| n.is("circle")).and_then(|c| c.number(2).ok()).or_else(|| h.number(1).ok())) {
            Some(d) => Some(d * u),
            None => drill_in_name(name).map(|f| across * f),
        };
        stacks.insert(name, Stack {
            shapes,
            absolute: ps.get("absolute").and_then(|a| a.at(1)).is_some_and(|a| a.eq_ignore_ascii_case("on")),
            across: if across == f64::MAX { 0.0 } else { across },
            drill,
            node: ps.clone(),
        });
    }

    // ---- Nets and rules
    let net = pcb.get("network").ok_or("no `(network`")?;
    let nu = unit_of(net, unit)?;
    let mut base = Rules { name: String::from("default"), width: 0.0, clearance: 0.0, layer_width: Vec::new(), vias: Vec::new(), only_layers: Vec::new() };
    for r in st.all("rule") {
        read_rule(r, su, &mut base)?;
    }
    for v in st.all("via") {
        base.vias.extend(v.words().iter().filter(|x| stacks.contains_key(**x)).map(|x| x.to_string()));
    }
    let mut net_names: Vec<String> = Vec::new();
    let mut net_ids: HashMap<String, usize> = HashMap::new();
    let mut pin_net: HashMap<String, usize> = HashMap::new();
    let mut own_rules: HashMap<usize, Node> = HashMap::new();
    for n in net.all("net") {
        let name = n.need(1)?;
        let id = *net_ids.entry(String::from(name)).or_insert_with(|| {
            net_names.push(String::from(name));
            net_names.len()
        });
        for k in n.kids() {
            if k.is("pins") || k.is("order") || k.is("comp_order") || k.is("fromto") {
                for p in k.words() {
                    pin_net.insert(String::from(p), id);
                }
            } else if k.is("rule") {
                own_rules.insert(id, k.clone());
            }
        }
    }
    let read_class = |c: &Node, r: &mut Rules| -> Result<(), String> {
        for x in c.all("rule") {
            read_rule(x, nu, r)?;
        }
        for x in c.all("layer_rule") {
            if let (Some(l), Some(rule)) = (x.at(1), x.get("rule")) {
                let mut t = r.clone();
                read_rule(rule, nu, &mut t)?;
                for k in 0..nl {
                    if bits(l) & 1 << k != 0 && t.width != r.width {
                        r.layer_width.push((k, t.width));
                    }
                }
            }
        }
        for x in c.all("circuit") {
            for v in x.all("use_via") {
                r.vias = v.words().iter().map(|s| s.to_string()).collect();
            }
            for l in x.all("use_layer") {
                r.only_layers = l.words().iter().map(|s| s.to_string()).collect();
            }
        }
        Ok(())
    };
    let mut classes = vec![base.clone()];
    let mut class_of = vec![0; net_names.len() + 1];
    for c in net.all("class") {
        let name = c.need(1)?;
        let mut r = Rules { name: String::from(name), layer_width: Vec::new(), only_layers: Vec::new(), ..base.clone() };
        read_class(c, &mut r)?;
        for n in c.words().iter().skip(1) {
            if let Some(id) = net_ids.get(*n) {
                class_of[*id] = classes.len();
            }
        }
        classes.push(r);
    }
    let mut own: Vec<(&usize, &Node)> = own_rules.iter().collect();
    own.sort_by_key(|x| *x.0);
    for (id, rule) in own {
        let mut r = classes[class_of[*id]].clone();
        read_rule(rule, nu, &mut r)?;
        r.name = format!("{}:{}", r.name, net_names[*id - 1]);
        class_of[*id] = classes.len();
        classes.push(r);
    }
    // Two names that differ only in blanks must stay two nets.
    let mut taken: HashMap<String, usize> = HashMap::new();
    let shown: Vec<String> = net_names.iter().enumerate().map(|(k, n)| {
        let t = safe(n);
        if taken.insert(t.clone(), k).is_some() { format!("{}~{}", t, k + 1) } else { t }
    }).collect();

    // ---- What the file beside this one says
    let mut extra = match &o.extra {
        Some(p) => {
            let spelled: Vec<Vec<String>> = net_names.iter().zip(&shown).map(|(a, b)| vec![b.clone(), a.clone()]).collect();
            Some(Extra::read(p, &spelled, &names)?)
        }
        None => None,
    };
    let mut priority: HashMap<usize, u32> = HashMap::new();
    let mut gaps: HashMap<usize, u64> = HashMap::new();
    if let Some(x) = &extra {
        for id in 1..=net_names.len() {
            let (width, clearance, first) = x.rules(id);
            let gap = x.pairs.iter().find(|p| p.nets.0 == id || p.nets.1 == id).and_then(|p| p.gap);
            if width.is_none() && clearance.is_none() && first.is_none() && gap.is_none() {
                continue;
            }
            let mut r = classes[class_of[id]].clone();
            r.name = format!("{}:{}", r.name, net_names[id - 1]);
            if let Some(w) = width {
                (r.width, r.layer_width) = (w as f64, Vec::new());
            }
            if let Some(c) = clearance {
                if (c as f64) < r.clearance {
                    notes.push(format!("{}: the design asks for {} mm of clearance, more than the extra file; the larger counts", shown[id - 1], text::mm(r.clearance as i64)));
                }
                r.clearance = r.clearance.max(c as f64);
            }
            class_of[id] = classes.len();
            first.map(|p| priority.insert(classes.len(), p));
            gap.map(|g| gaps.insert(classes.len(), g));
            classes.push(r);
        }
        for (name, s) in stacks.iter_mut() {
            if let Some(d) = x.hole("via_holes_mm", &[name])? {
                if d >= s.across && s.across > 0.0 {
                    return Err(format!("{}: board.via_holes_mm: a hole of {} mm doesn't fit in `{}`", x.path, d / 1e6, name));
                }
                s.drill = Some(d);
            }
        }
    }
    let whole = |s: &Stack| s.shapes.iter().fold(0, |a, x| a | x.0) == every;
    let mut vias: Vec<(String, u64, u64)> = Vec::new();
    let mut class_via = Vec::new();
    for c in &classes {
        let pick = c.vias.iter().chain(&base.vias).find(|v| stacks.get(v.as_str()).is_some_and(|s| whole(s)));
        match pick {
            Some(v) => {
                let s = &stacks[v.as_str()];
                let d = s.shapes.iter().map(|x| x.1.bounds()).fold(0.0, |a: f64, b| a.max(b.2 - b.0).max(b.3 - b.1));
                let drill = s.drill.unwrap_or(d / 2.0);
                let e = (v.clone(), d.round() as u64, drill.round().max(2.0) as u64);
                class_via.push(Some(e.clone()));
                if !vias.contains(&e) {
                    vias.push(e);
                }
            }
            None => class_via.push(None),
        }
    }
    let mut used: Vec<bool> = vec![false; classes.len()];
    (1..=net_names.len()).for_each(|n| used[class_of[n]] = true);
    if net_names.is_empty() {
        return Err(String::from("no nets"));
    }
    for (k, c) in classes.iter().enumerate().filter(|(k, _)| used[*k]) {
        if c.width <= 0.0 {
            return Err(format!("class `{}` has no track width, and neither does the board", c.name));
        }
        if class_via[k].is_none() && nl > 1 {
            return Err(format!("class `{}` has no via through all layers; swiftroute doesn't do blind or buried vias", c.name));
        }
        if !c.only_layers.is_empty() {
            notes.push(format!("class `{}` prefers its layers {} (a high price elsewhere, not a ban)", c.name, c.only_layers.join(" ")));
        }
    }
    let clr_of = |n: usize| if n == 0 { base.clearance } else { classes[class_of[n]].clearance } as u64;

    // ---- Parts and their pins
    let place = pcb.get("placement").unwrap_or(&empty);
    let pu = unit_of(place, unit)?;
    let turn_first = place.get("place_control").and_then(|c| c.get("flip_style")).and_then(|f| f.at(1)).is_some_and(|f| f.eq_ignore_ascii_case("rotate_first"));
    let images: HashMap<&str, &Node> = lib.all("image").filter_map(|i| i.at(1).map(|n| (n, i))).collect();
    let mut pins: Vec<Pin> = Vec::new();
    let mut keepouts: Vec<(u32, Shape)> = Vec::new();
    let mut unplaced = Vec::new();
    let flip = |b: u32| -> u32 { (0..nl).filter(|k| b & 1 << k != 0).fold(0, |a, k| a | 1 << (nl - 1 - k)) };
    let ban = |n: &Node, u: f64| -> Result<Vec<(u32, Shape)>, String> {
        let mut out = Vec::new();
        for k in n.kids() {
            let kind = k.at(0).unwrap_or("").to_ascii_lowercase();
            if !["keepout", "wire_keepout", "via_keepout"].contains(&kind.as_str()) {
                continue;
            }
            let windows: Vec<Vec<P>> = windows_of(k, u)?;
            for s in k.kids().iter().skip(1).filter(|s| !s.kids().is_empty()) {
                if let Some((l, sh)) = shape(s, u)? {
                    let sh = match sh {
                        Shape::Area(mut v, r) => {
                            v.extend(windows.clone());
                            Shape::Area(v, r)
                        }
                        other => other,
                    };
                    let b = bits(&l);
                    let layers = match kind.as_str() {
                        "wire_keepout" => b,
                        "via_keepout" => VIA,
                        _ => b | VIA,
                    };
                    if b != 0 {
                        out.push((layers, sh));
                    }
                }
            }
        }
        Ok(out)
    };
    for (b, s) in ban(st, su)? {
        keepouts.push((b, s.map(&local)));
    }
    let mut seen_pins: HashMap<String, usize> = HashMap::new();
    for comp in place.all("component") {
        let image_name = comp.need(1)?;
        let image = match images.get(image_name) {
            Some(i) => *i,
            None => return Err(format!("the library has no image `{}`", image_name)),
        };
        let iu = unit_of(image, lu)?;
        let bans = ban(image, iu)?;
        for p in comp.all("place") {
            let part = p.need(1)?;
            if p.numbers(2).is_err() && p.at(2).is_none() || p.at(3).is_none() {
                unplaced.push(String::from(part));
                continue;
            }
            let (x, y) = (p.number(2)? * pu, p.number(3)? * pu);
            let back = p.at(4).is_some_and(|s| s.eq_ignore_ascii_case("back"));
            let deg = if p.at(5).is_some() { p.number(5)? } else { 0.0 };
            let set = move |q: P| -> P {
                let q = if !back {
                    turned(q, deg)
                } else if turn_first {
                    let t = turned(q, deg);
                    (-t.0, t.1)
                } else {
                    turned((-q.0, q.1), deg)
                };
                local((q.0 + x, q.1 + y))
            };
            for (b, s) in &bans {
                let b = if back { flip(b & every) | b & VIA } else { *b };
                keepouts.push((b, s.map(&set)));
            }
            for pin in image.all("pin") {
                let own_turn = match pin.get("rotate") {
                    Some(r) => r.number(1)?,
                    None => 0.0,
                };
                let f: Vec<&str> = pin.words();
                if f.len() < 4 {
                    return Err(format!("a pin of image `{}` lacks a field", image_name));
                }
                let ps = f[0];
                let at = (number(f[2])? * iu, number(f[3])? * iu);
                let stack = match stacks.get(ps) {
                    Some(s) => s,
                    None => return Err(format!("the library has no padstack `{}`", ps)),
                };
                let full = format!("{}-{}", part, f[1]);
                let id = pin_net.get(&full).copied().unwrap_or(0);
                *seen_pins.entry(full).or_default() += 1;
                let put = move |q: P| -> P {
                    let q = turned(q, own_turn);
                    set((q.0 + at.0, q.1 + at.1))
                };
                let shapes: Vec<(u32, Shape)> = stack.shapes.iter().map(|(b, s)| (if back && !stack.absolute { flip(*b) } else { *b }, s.map(&put))).collect();
                let all = shapes.iter().fold(0, |a, s| a | s.0);
                // KiCad numbers a part's pads of one name: 5, 5@1, 5@2. They are one pin.
                let pin_name = f[1].rsplit_once('@').filter(|x| !x.0.is_empty() && !x.1.is_empty() && x.1.bytes().all(|c| c.is_ascii_digit())).map_or(f[1], |x| x.0);
                pins.push(Pin { name: format!("{}.{}", part, pin_name), net: id, shapes, at: set(at), through: nl > 1 && all == every, across: stack.across, stack: String::from(ps) });
            }
        }
    }
    if !unplaced.is_empty() {
        notes.push(format!("{} parts have no place yet and are left out: {}", unplaced.len(), unplaced.join(" ")));
    }
    let mut missing: Vec<&String> = pin_net.keys().filter(|p| !seen_pins.contains_key(*p)).collect();
    missing.sort();
    if !missing.is_empty() && unplaced.is_empty() {
        notes.push(format!("{} pins of the netlist are on no part: {}", missing.len(), missing.iter().take(8).map(|s| s.as_str()).collect::<Vec<_>>().join(" ")));
    }

    // ---- Planes
    let mut planes: Vec<Plane> = Vec::new();
    for p in st.all("plane") {
        let id = match net_ids.get(p.need(1)?) {
            Some(id) => *id,
            None => continue,
        };
        let windows = windows_of(p, su)?;
        for s in p.kids().iter().skip(2).filter(|s| !s.kids().is_empty()) {
            if let Some((l, Shape::Area(mut v, _))) = shape(s, su)? {
                v.extend(windows.clone());
                let v: Vec<Vec<P>> = v.iter().map(|o| o.iter().map(|p| local(*p)).collect()).collect();
                for k in (0..nl).filter(|k| bits(&l) & 1 << k != 0) {
                    planes.push(Plane { later: false, net: id, layer: k, outlines: v.clone() });
                }
            }
        }
    }
    let sheet = vec![vec![(0.0, 0.0), (wide, 0.0), (wide, high), (0.0, high)]];
    for (k, nets) in &power {
        for id in nets.iter().filter_map(|n| net_ids.get(n)) {
            if !planes.iter().any(|p| p.net == *id && p.layer == *k) {
                planes.push(Plane { later: false, net: *id, layer: *k, outlines: sheet.clone() });
            }
        }
    }
    if let Some(x) = &extra {
        for id in 1..=net_names.len() {
            for l in x.pours(id) {
                let k = names.iter().position(|n| *n == l).unwrap_or(0);
                planes.push(Plane { later: true, net: id, layer: k, outlines: sheet.clone() });
            }
        }
    }
    let covers = |p: &Plane| {
        let (x0, y0, x1, y1) = Shape::Area(p.outlines.clone(), 0.0).bounds();
        (x1 - x0) * (y1 - y0) >= 0.6 * wide * high
    };
    // A layer marked `power` is left to a plane. But an outer one that no plane is on, for no net that the
    // file names, has nothing to give way to, and a two-layer board can't be routed without it.
    power.retain(|(k, nets)| {
        let bare = (*k == 0 || k + 1 == nl) && !nets.iter().any(|n| net_ids.contains_key(n)) && !planes.iter().any(|p| p.layer == *k && covers(p));
        if bare {
            notes.push(format!("{} is marked as a power layer but has no plane, so tracks may use it", names[*k]));
        }
        !bare
    });
    let mut plane_layers: Vec<usize> = power.iter().map(|p| p.0).collect();
    plane_layers.extend(planes.iter().filter(|p| p.layer > 0 && p.layer + 1 < nl && covers(p)).map(|p| p.layer));
    let inner = plane_layers.clone();
    if o.route_planes {
        plane_layers.retain(|k| o.plane_only.contains(&names[*k]));
    }
    // Zones that join any pad of their net on their layer.
    let mut zones = vec![0u32; net_names.len() + 1];
    for p in planes.iter().filter(|p| covers(p) && (!o.trust_planes || inner.contains(&p.layer))) {
        zones[p.net] |= 1 << p.layer;
    }

    if let Some(form) = &o.form {
        let ground = net_ids.iter().find(|n| n.0.eq_ignore_ascii_case("GND")).map(|n| *n.1).or_else(|| {
            (1..=net_names.len()).filter(|n| zones[*n] != 0).max_by_key(|n| pins.iter().filter(|p| p.net == *n).count())
        });
        let mut drilled: Vec<(String, f64)> = pins.iter().filter(|p| p.through).map(|p| (p.stack.clone(), p.across / 1e6)).collect();
        drilled.sort_by(|a, b| a.partial_cmp(b).unwrap());
        drilled.dedup();
        // Endings that are pairs more often than not; good enough for a question, not for a rule.
        let mut also = Vec::new();
        for (p, q) in [("DP", "DM"), ("CANH", "CANL"), ("CAN_H", "CAN_L"), ("D+", "D-")] {
            for (k, n) in net_names.iter().enumerate() {
                if let Some(m) = n.strip_suffix(p).and_then(|s| net_names.iter().position(|x| x.strip_suffix(q) == Some(s))) {
                    also.push((k, m));
                }
            }
        }
        also.retain(|x| !pairs(&net_names).contains(x));
        let facts = extra::Facts {
            board: String::from(from.rsplit('/').next().unwrap_or(from)),
            layers: names.clone(),
            nets: (1..=net_names.len()).filter(|n| Some(*n) != ground).map(|n| {
                let mut p: Vec<String> = pins.iter().filter(|p| p.net == n).map(|p| safe(&p.name)).collect();
                p.dedup();
                (shown[n - 1].clone(), p, planes.iter().any(|p| p.net == n))
            }).collect(),
            ground: ground.map(|g| shown[g - 1].clone()),
            pads: drilled,
            vias: vias.iter().map(|v| (v.0.clone(), v.1 as f64 / 1e6, v.2 as f64 / 1e6)).collect(),
            pairs: pairs(&net_names).into_iter().chain(also).collect::<Vec<_>>().iter().map(|p| (shown[p.0].clone(), shown[p.1].clone())).collect(),
        };
        text::write(form, &extra::form(&facts))?;
        return Ok(format!("wrote {}: a form for what `{}` can't say. docs/EXTRA.md explains how to fill it in; then\n  swiftroute import {} --extra {}\n", form, from, from, form));
    }

    // ---- Copper that is there already
    let wiring = pcb.get("wiring").unwrap_or(&empty);
    let wu = unit_of(wiring, unit)?;
    let mut kept: Vec<Kept> = Vec::new();
    let mut dropped = 0;
    for n in wiring.kids().iter().skip(1) {
        let is_via = n.is("via");
        if !is_via && !n.is("wire") {
            continue;
        }
        let id = n.get("net").and_then(|x| x.at(1)).and_then(|x| net_ids.get(x)).copied().unwrap_or(0);
        let kind = n.get("type").and_then(|t| t.at(1)).unwrap_or("route").to_ascii_lowercase();
        let locked = kind == "fix" || kind == "protect";
        let poured = zones[id] != 0 || planes.iter().any(|p| p.net == id);
        if !locked && !(o.keep == "all" || o.keep == "pours" && (poured || id == 0)) {
            dropped += 1;
            continue;
        }
        let abs = |p: P| ((p.0 + ox).round() as i64, (p.1 + oy).round() as i64);
        if is_via {
            let ps = n.need(1)?;
            let stack = stacks.get(ps).ok_or_else(|| format!("the library has no padstack `{}`", ps))?;
            for q in n.numbers(2)?.chunks_exact(2) {
                let c = local((q[0] * wu, q[1] * wu));
                let mut items = Vec::new();
                for (b, s) in &stack.shapes {
                    let s = s.map(&|p: P| (p.0 + c.0, c.1 - p.1));
                    items.extend(blocks(&s, 50_000.0).0.iter().filter_map(|x| piece(x, true, id as u32, b | VIA, clr_of(id))));
                }
                merge_layers(&mut items);
                let (x, y) = abs(c);
                let d = stack.drill.unwrap_or(stack.across / 2.0);
                kept.push(Kept {
                    net: id,
                    back: if locked { Vec::new() } else { vec![Node::List(vec![w("via"), w(id), w(x), w(y), w(ps)])] },
                    items,
                    hole: Some((c.0.max(0.0) as u64, c.1.max(0.0) as u64, (d / 2.0).ceil() as u64)),
                });
            }
            continue;
        }
        for s in n.kids().iter().skip(1).filter(|s| !s.kids().is_empty()) {
            let (l, sh) = match shape(s, wu)? {
                Some(x) => x,
                None => continue,
            };
            let sh = sh.map(&local);
            let layers = bits(&l);
            let mut back = Vec::new();
            if let (Shape::Line(v, r), false) = (&sh, locked) {
                for q in v.windows(2) {
                    let (a, b) = (abs(q[0]), abs(q[1]));
                    back.push(Node::List(vec![w("seg"), w(id), w(layers.trailing_zeros()), w(a.0), w(a.1), w(b.0), w(b.1), w((r * 2.0).round())]));
                }
            } else if !locked {
                notes.push(format!("a filled wire of `{}` is kept clear of, but can't be written back", if id == 0 { "no net" } else { &net_names[id - 1] }));
            }
            let items = blocks(&sh, 100_000.0).0.iter().filter_map(|x| piece(x, true, id as u32, layers, clr_of(id))).collect();
            kept.push(Kept { net: id, back, items, hole: None });
        }
    }

    // ---- What is joined already: pads and kept copper that touch, or lie in one partial plane.
    let mut land: Vec<Vec<Item>> = Vec::new(); // the pieces of each pin that a track may land on
    let mut cover: Vec<Vec<Item>> = Vec::new(); // boxes around those that the landing pieces miss
    for p in &pins {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for (layers, s) in &p.shapes {
            // Fine rows on a fine pin, where every bit of room counts, and no more than about 80 of them.
            let (_, y0, _, y1) = s.bounds();
            let (out, inn) = blocks(s, (p.across / 16.0).clamp(10_000.0, 50_000.0).max((y1 - y0) / 80.0));
            let clr = clr_of(p.net);
            if out == inn || p.net == 0 {
                a.extend(out.iter().filter_map(|x| piece(x, true, p.net as u32, *layers, clr)));
            } else {
                a.extend(inn.iter().filter_map(|x| piece(x, false, p.net as u32, *layers, clr)));
                b.extend(out.iter().filter_map(|x| piece(x, true, p.net as u32, *layers, clr)));
            }
        }
        merge_layers(&mut a);
        merge_layers(&mut b);
        // The piece under the pin's own point first: tracks aim at it.
        let off = |i: &Item| (p.at.0 - i.x as f64).abs().max(0.0) + (p.at.1 - i.y as f64).abs();
        a.sort_by(|i, j| off(i).total_cmp(&off(j)));
        land.push(a);
        cover.push(b);
    }
    let np = pins.len();
    let total = np + kept.len();
    let mut lead: Vec<usize> = (0..total).collect();
    fn find(lead: &mut [usize], mut a: usize) -> usize {
        while lead[a] != a {
            lead[a] = lead[lead[a]];
            a = lead[a];
        }
        a
    }
    let mut of_net: Vec<Vec<usize>> = vec![Vec::new(); net_names.len() + 1];
    for (k, p) in pins.iter().enumerate() {
        of_net[p.net].push(k);
    }
    for (k, c) in kept.iter().enumerate() {
        of_net[c.net].push(np + k);
    }
    for (n, nodes) in of_net.iter().enumerate().skip(1) {
        for (i, &a) in nodes.iter().enumerate() {
            for &b in &nodes[i + 1..] {
                if a < np && b < np {
                    continue; // two pads that touch are still two pads to the checker
                }
                let (x, y) = (if a < np { &land[a] } else { &kept[a - np].items }, if b < np { &land[b] } else { &kept[b - np].items });
                if x.iter().any(|e| y.iter().any(|f| swiftroute_check::touch(e, f))) {
                    let (p, q) = (find(&mut lead, a), find(&mut lead, b));
                    lead[p.max(q)] = p.min(q);
                }
            }
        }
        let mut firsts: Vec<(&Plane, usize)> = Vec::new();
        for p in planes.iter().filter(|p| p.net == n && !covers(p)) {
            let mut first = None;
            for &a in nodes {
                // A pad that the plane only partly covers is joined all the same.
                let on = |i: &Item| {
                    let (x, y, w, h) = (i.x as f64, i.y as f64, (i.hw + i.r) as f64 * 0.9, (i.hh + i.r) as f64 * 0.9);
                    i.layers & 1 << p.layer != 0 && [(0.0, 0.0), (w, 0.0), (-w, 0.0), (0.0, h), (0.0, -h)].iter().any(|d| contains(&p.outlines, (x + d.0, y + d.1)))
                };
                if (if a < np { &land[a] } else { &kept[a - np].items }).iter().any(on) {
                    let a = find(&mut lead, a);
                    let f = *first.get_or_insert(a);
                    let f = find(&mut lead, f);
                    lead[a.max(f)] = a.min(f);
                }
            }
            // Planes of one net that meet on a layer are filled as one.
            if let Some(f) = first {
                for (q, g) in &firsts {
                    if q.layer == p.layer && meet(&q.outlines, &p.outlines) {
                        let (a, b) = (find(&mut lead, f), find(&mut lead, *g));
                        lead[a.max(b)] = a.min(b);
                    }
                }
                firsts.push((p, f));
            }
        }
    }
    // A net whose partial planes and copper already join all its pads needs no routing.
    let mut poured = vec![false; net_names.len() + 1];
    let mut half = Vec::new();
    for n in 1..=net_names.len() {
        poured[n] = zones[n] != 0;
        if !poured[n] && planes.iter().any(|p| p.net == n) {
            let groups: Vec<usize> = of_net[n].iter().filter(|a| **a < np).map(|a| find(&mut lead, *a)).collect();
            if groups.iter().all(|g| *g == groups[0]) {
                poured[n] = true;
                planes.iter().filter(|p| p.net == n).for_each(|p| zones[n] |= 1 << p.layer);
            } else {
                half.push(net_names[n - 1].clone());
            }
        }
    }
    if !half.is_empty() {
        notes.push(format!("the planes of {} don't reach all their pads: swiftroute routes the rest", half.join(" ")));
    }

    // ---- Write the board
    let edge_given = o.edge.or(extra.as_ref().and_then(|x| x.edge()));
    let edge = match edge_given {
        Some(e) => e as i64,
        // What board houses ask for beside a milled edge, or the clearance if that is more.
        None => base.clearance.max(300_000.0) as i64,
    };
    let edge = (edge + step - 1) / step * step;
    let holes_given = o.hole_clearance.or(extra.as_ref().and_then(|x| x.hole_clearance()));
    let hole_clearance = holes_given.unwrap_or(250_000);

    // ---- What the circuit needs, as widths, prices and levels of noise
    let layer_names: Vec<String> = names.iter().map(|n| safe(n)).collect();
    let mut tuned: Vec<Tuned> = Vec::new();
    let mut needs = None;
    if let Some(x) = &mut extra {
        let mut by_net: Vec<Vec<extra::Pad>> = (0..=net_names.len()).map(|_| Vec::new()).collect();
        for p in &pins {
            by_net[p.net].push(extra::Pad { name: safe(&p.name), at: (p.at.0 / 1e6, p.at.1 / 1e6), small: p.across / 1e6 });
        }
        let mut under: Vec<usize> = planes.iter().filter(|p| p.net == x.ground && covers(p)).map(|p| p.layer).collect();
        under.sort();
        under.dedup();
        let n = x.needs(&by_net, &under, &shown, &names);
        for id in (1..=net_names.len()).filter(|id| !poured[*id] && x.rules(*id).0.is_none()) {
            let c = class_of[id];
            if n.nets[id].start as f64 > classes[c].width {
                let mut r = classes[c].clone();
                r.name = format!("{}:{}", r.name.split(':').next().unwrap_or(""), net_names[id - 1]);
                r.width = n.nets[id].start as f64;
                r.layer_width.retain(|w| w.1 > r.width);
                priority.get(&c).copied().map(|p| priority.insert(classes.len(), p));
                gaps.get(&c).copied().map(|g| gaps.insert(classes.len(), g));
                class_of[id] = classes.len();
                class_via.push(class_via[c].clone());
                classes.push(r);
            }
        }
        // Widths for an impedance, a class for each such net. Any plane inside carries the returning current.
        let mut planed: Vec<usize> = under.iter().copied().chain(inner.iter().copied()).collect();
        planed.sort();
        planed.dedup();
        let mut cost = n.nets.iter().map(|e| e.price.clone()).collect::<Vec<_>>();
        for id in (1..=net_names.len()).filter(|id| !poured[*id] && x.rules(*id).0.is_none()) {
            let Some((z, pair)) = x.ohms(id) else { continue };
            let c = class_of[id];
            let near = classes[c].clearance / 1e6;
            let s = x.stack(&layer_names, &planed, under.iter().map(|k| (*k, near)).collect())?;
            let gap = pair.map(|g| (g.unwrap_or(0) as f64 / 1e6).max(near));
            let known = tuned.iter().find(|t: &&Tuned| t.ohms == z && t.gap == gap && t.near == near).map(|t| t.widths.clone());
            let widths = known.unwrap_or_else(|| s.widths(z, gap));
            tuned.push(Tuned { net: id, ohms: z, gap, near, widths: widths.clone(), stack: s });
            let Some(first) = widths.iter().flatten().next() else {
                notes.push(format!("{}: no plane is near any layer, so {} ohm means nothing here", shown[id - 1], z));
                continue;
            };
            let mut r = classes[c].clone();
            r.name = format!("{}:{}", r.name.split(':').next().unwrap_or(""), net_names[id - 1]);
            r.width = widths[0].unwrap_or(*first) * 1e6;
            r.layer_width = widths.iter().enumerate().filter_map(|(l, w)| w.map(|w| (l, w * 1e6))).collect();
            priority.get(&c).copied().map(|p| priority.insert(classes.len(), p));
            if let Some(g) = gap {
                gaps.insert(classes.len(), (g * 1e6).round() as u64);
            }
            class_of[id] = classes.len();
            class_via.push(class_via[c].clone());
            classes.push(r);
            if cost[id].is_empty() {
                cost[id] = vec![100; nl];
            }
            // Without a plane beside it a track has no steady impedance.
            (0..nl).filter(|l| widths[*l].is_none()).for_each(|l| cost[id][l] *= 3);
        }
        let mut n = n;
        // The width is the impedance's now, and doesn't grow for a current.
        tuned.iter().filter(|t| t.widths.iter().any(|w| w.is_some())).for_each(|t| n.nets[t.net].want.clear());
        for (e, c) in n.nets.iter_mut().zip(cost) {
            if c.iter().any(|c| *c != 100) {
                e.price = c;
            }
        }
        used = vec![false; classes.len()];
        (1..=net_names.len()).for_each(|n| used[class_of[n]] = true);
        needs = Some(n);
    }
    let least = |f: &dyn Fn(&Rules) -> f64| classes.iter().enumerate().filter(|(k, _)| used[*k]).map(|(_, c)| f(c)).fold(f64::MAX, f64::min) as i64;
    let mut marks = Vec::new();
    for p in pins.iter().filter(|p| p.net != 0) {
        let b = p.shapes.iter().map(|s| s.1.bounds()).fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        let (sx, sy) = (b.2 - b.0, b.3 - b.1);
        if sy < sx + 1.0 {
            marks.push((1, p.at.1.round() as i64));
        }
        if sx < sy + 1.0 {
            marks.push((0, p.at.0.round() as i64));
        }
    }
    let least_clr = least(&|c| c.clearance);
    let (pitch, gx, gy) = choose_grid(&marks, least(&|c| c.width) + least_clr, o.pitch, edge, step);
    // The two tracks of a pair lie a whole number of cells apart: the width for the gap that this gives.
    let mut same: Vec<(f64, f64, f64, Vec<Option<(f64, f64)>>)> = Vec::new();
    for t in &tuned {
        let (Some(g), true) = (t.gap, t.widths.iter().any(|w| w.is_some())) else { continue };
        let on = match same.iter().find(|s| (s.0, s.1, s.2) == (t.ohms, g, t.near)) {
            Some(s) => s.3.clone(),
            None => t.stack.pair_on_grid(t.ohms, g, pitch as f64 / 1e6),
        };
        let c = class_of[t.net];
        classes[c].layer_width = on.iter().enumerate().filter_map(|(l, w)| w.map(|w| (l, w.0 * 1e6))).collect();
        if let Some(w) = on.iter().flatten().next() {
            classes[c].width = on[0].unwrap_or(*w).0 * 1e6;
        }
        // The router rounds width and gap to whole cells: halfway between the layers' gaps suits each.
        let all: Vec<f64> = on.iter().enumerate().filter(|(l, _)| !plane_layers.contains(l)).filter_map(|(_, w)| w.map(|w| w.1)).collect();
        let (low, high) = all.iter().fold((f64::MAX, 0.0f64), |a, g| (a.0.min(*g), a.1.max(*g)));
        gaps.insert(c, if all.is_empty() { 0 } else { ((low + high) / 2.0 * 1e6).floor() as u64 });
        same.push((t.ohms, g, t.near, on));
    }
    let mut s = String::from("swiftroute-board 1\n");
    let file = from.rsplit('/').next().unwrap_or(from);
    let _ = writeln!(s, "# from {}", safe(file));
    let _ = writeln!(s, "origin {} {}", ox as i64, oy as i64);
    let _ = writeln!(s, "area {} {} {} {}", edge, edge, wide as i64 - edge, high as i64 - edge);
    let _ = writeln!(s, "pitch {}\ngrid {} {}\nhole_clearance {}", pitch, gx, gy, hole_clearance);
    if let Some(c) = o.copper_to_hole {
        let _ = writeln!(s, "#copper_to_hole {}", c);
    }
    if let Some(w) = o.neck {
        let _ = writeln!(s, "#neck {}", w);
    }
    for k in 0..nl {
        let _ = writeln!(s, "layer {} {}{}", layer_names[k], dirs[k], if plane_layers.contains(&k) { " plane" } else { "" });
    }
    for (k, c) in classes.iter().enumerate().filter(|(k, _)| used[*k]) {
        let (d, h) = class_via[k].as_ref().map(|v| (v.1, v.2)).unwrap_or((2 * c.width as u64, c.width as u64));
        let _ = write!(s, "class {}~{} width {} clearance {} via {} {}", safe(&c.name), k, even(c.width), c.clearance.ceil() as u64, d, h);
        for (l, x) in &c.layer_width {
            let _ = write!(s, " layer_width {} {}", l, even(*x));
        }
        if let Some(g) = gaps.get(&k) {
            let _ = write!(s, " gap {}", g);
        }
        if let Some(p) = priority.get(&k) {
            let _ = write!(s, " priority {}", p);
        }
        if !c.only_layers.is_empty() {
            for l in (0..nl).filter(|l| !c.only_layers.contains(&names[*l])) {
                let _ = write!(s, " layer_cost {} 2000", l);
            }
        }
        s.push('\n');
    }
    for n in 1..=net_names.len() {
        let c = class_of[n];
        let _ = writeln!(s, "net {} {} {}~{}{}", n, shown[n - 1], safe(&classes[c].name), c, if poured[n] { " pour" } else { "" });
    }
    for n in 1..=net_names.len() {
        for k in (0..nl).filter(|k| poured[n] && zones[n] & 1 << k != 0) {
            let _ = writeln!(s, "zone {} {}", shown[n - 1], layer_names[k]);
        }
    }
    // Every plane that covers most of the board, for tools/elec.py.
    let mut wide_planes: Vec<(usize, usize)> = planes.iter().filter(|p| covers(p)).map(|p| (p.net, p.layer)).collect();
    wide_planes.sort();
    wide_planes.dedup();
    for (n, k) in wide_planes {
        let _ = writeln!(s, "fill {} {}", shown[n - 1], layer_names[k]);
    }
    if let (Some(x), Some(n)) = (&extra, &needs) {
        let row = |v: &[f64]| v.iter().map(|x| (x * 1e6).round().to_string()).collect::<Vec<_>>().join(" ");
        let list = |v: &[u64]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ");
        let _ = writeln!(s, "copper {}", row(&x.copper));
        if nl > 1 {
            let _ = writeln!(s, "gaps {}", row(&x.gaps));
        }
        if let Some(t) = tuned.first() {
            let _ = writeln!(s, "#er {}\n#mask {} {}", t.stack.er.iter().map(|e| e.to_string()).collect::<Vec<_>>().join(" "), (t.stack.mask.0 * 1e6).round(), t.stack.mask.1);
            t.stack.planes.iter().for_each(|k| { let _ = writeln!(s, "#plane {}", layer_names[*k]); });
            t.stack.beside.iter().for_each(|b| { let _ = writeln!(s, "#beside {} {}", layer_names[b.0], (b.1 * 1e6).round()); });
        }
        let _ = writeln!(s, "height {}", list(&n.height));
        for (a, b, d) in &n.near {
            let _ = writeln!(s, "near {} {} {}", a, b, d);
        }
        for (id, e) in n.nets.iter().enumerate().skip(1) {
            if let Some((short, loud, soft, vias)) = e.elec {
                let _ = writeln!(s, "elec {} {} {} {} {}", shown[id - 1], short, loud, soft, vias);
            }
            for (word, v) in [("want", &e.want), ("price", &e.price)] {
                if !v.is_empty() && !poured[id] {
                    let _ = writeln!(s, "{} {} {}", word, shown[id - 1], list(v));
                }
            }
        }
        for m in &x.matches {
            let _ = writeln!(s, "group {} {} {}{}", safe(&m.name), m.length, m.tolerance, m.nets.iter().map(|n| format!(" {}", shown[*n - 1])).collect::<String>());
        }
    }
    let mut paired = vec![false; net_names.len() + 1];
    let mut named: Vec<(usize, usize)> = extra.as_ref().map(|x| x.pairs.iter().filter(|p| p.gap.is_some() || p.ohms.is_some()).map(|p| (p.nets.0 - 1, p.nets.1 - 1)).collect()).unwrap_or_default();
    for p in net.all("pair") {
        for ns in p.all("nets") {
            if let (Some(a), Some(b)) = (ns.at(1).and_then(|a| net_ids.get(a)), ns.at(2).and_then(|b| net_ids.get(b))) {
                named.push((*a - 1, *b - 1));
            }
        }
    }
    named.extend(pairs(&net_names));
    for (a, b) in named {
        if a != b && !paired[a] && !paired[b] {
            (paired[a], paired[b]) = (true, true);
            let _ = writeln!(s, "pair {} {}", shown[a], shown[b]);
        }
    }
    let line = |s: &mut String, what: &str, i: &Item, end: &str| {
        let _ = writeln!(s, "{} {} {} {} {} {} {} {} {}{}", what, i.net, i.layers, i.x, i.y, i.hw, i.hh, i.r, i.clr, end);
    };
    let mut unsized_holes = 0;
    for (k, p) in pins.iter().enumerate() {
        let root = find(&mut lead, k) + 1;
        let more = format!(" {}", root);
        for i in &land[k] {
            line(&mut s, if p.net == 0 { "item" } else { "pad" }, i, if p.net == 0 { "" } else { &more });
            let _ = writeln!(s, "pin {}", safe(&p.name));
        }
        for i in &cover[k] {
            line(&mut s, "item", i, "");
        }
        // The file doesn't say how large a pad's hole is. No hole is wider than its pad.
        if p.through && p.at.0 >= 0.0 && p.at.1 >= 0.0 {
            let given = match &extra {
                Some(x) => x.hole("pad_holes_mm", &[&p.stack, &safe(&p.name), &p.name])?,
                None => None,
            };
            unsized_holes += given.is_none() as usize;
            let _ = writeln!(s, "hole {} {} {}", p.at.0.round() as u64, p.at.1.round() as u64, (given.unwrap_or(p.across) / 2.0).ceil() as u64);
        }
        // Room for the spokes that join a drilled pad to its pour.
        if o.thermal && p.through && poured[p.net] {
            for l in (0..nl).filter(|l| zones[p.net] & 1 << l != 0 && !plane_layers.contains(l)) {
                for i in land[k].iter().filter(|i| i.layers & 1 << l != 0) {
                    line(&mut s, "item", &Item { layers: 1 << l, r: i.r + 500_000, clr: least_clr.max(0) as u64, ..*i }, "");
                }
            }
        }
    }
    let mut back = Vec::new();
    for (k, c) in kept.iter().enumerate() {
        let more = format!(" {}", find(&mut lead, np + k) + 1);
        for i in &c.items {
            line(&mut s, if c.net == 0 { "item" } else { "pad" }, i, if c.net == 0 { "" } else { &more });
        }
        if let Some((x, y, r)) = c.hole {
            let _ = writeln!(s, "hole {} {} {}", x, y, r);
        }
        back.extend(c.back.iter().cloned());
    }
    // The boxes that a plane fills: the fill leaves room around other nets' pads, and so do these.
    let filled = |p: &Plane| -> Vec<Item> {
        let room = 500_000.0;
        let others: Vec<(f64, f64, f64, f64)> = pins.iter().filter(|q| q.net != p.net).flat_map(|q| &q.shapes).filter(|q| q.0 & 1 << p.layer != 0).map(|q| q.1.bounds()).collect();
        let mut out = Vec::new();
        for r in rows(&p.outlines, 100_000.0).0 {
            let n = ((r.y1 - r.y0) / 100_000.0).ceil().max(1.0);
            for k in 0..n as usize {
                let (ya, yb) = (r.y0 + (r.y1 - r.y0) * k as f64 / n, r.y0 + (r.y1 - r.y0) * (k + 1) as f64 / n);
                let mut spans = vec![(r.x0, r.x1)];
                for q in others.iter().filter(|q| q.1 - room < yb && q.3 + room > ya) {
                    spans = spans.iter().flat_map(|s| [(s.0, s.1.min(q.0 - room)), (s.0.max(q.2 + room), s.1)]).filter(|s| s.1 - s.0 > 1_000.0).collect();
                }
                out.extend(spans.iter().filter_map(|(xa, xb)| piece(&Block { x0: *xa, y0: ya, x1: *xb, y1: yb, r: 0.0 }, true, 0, 0, 0)));
            }
        }
        out
    };
    // Pours that a track must not cut in two. The poured net with the most plane, ground as a
    // rule, is meant to flow around tracks, and so is a pour that comes after the routing.
    if o.guard {
        let size = |n: usize| planes.iter().filter(|p| p.net == n).map(|p| p.outlines.iter().map(|x| area_of(x)).fold(0.0, f64::max)).sum::<f64>();
        let ground = (1..=net_names.len()).filter(|n| poured[*n]).max_by(|a, b| size(*a).total_cmp(&size(*b))).unwrap_or(0);
        for p in planes.iter().filter(|p| poured[p.net] && p.net != ground && !p.later && !plane_layers.contains(&p.layer)) {
            for i in filled(p) {
                let _ = writeln!(s, "guard {} {} {} {} {} {}", 1u32 << p.layer, i.x, i.y, i.hw, i.hh, p.net);
            }
        }
    }
    // Copper that stays put makes and minds noise too: pads, pours, and above all the loop that
    // carries a switching stage's fast current.
    if let (Some(x), Some(n)) = (&extra, &needs) {
        for p in pins.iter().filter(|p| p.net != 0) {
            let bits = p.shapes.iter().fold(0, |a, q| a | q.0) & every;
            let (_, loud, soft, _) = n.nets[p.net].elec.unwrap_or_default();
            if let Some((x0, y0, x1, y1)) = p.shapes.first().map(|q| q.1.bounds()).filter(|b| b.0 >= 0.0 && b.1 >= 0.0) {
                for (level, kind) in [(loud, "loud"), (soft, "soft")].iter().filter(|l| l.0 > 0) {
                    let _ = writeln!(s, "hum {} {} {} {} {} {} {}", bits, ((x0 + x1) / 2.0).round(), ((y0 + y1) / 2.0).round(), ((x1 - x0) / 2.0).ceil(), ((y1 - y0) / 2.0).ceil(), kind, level);
                }
                if x.loop_pads(p.net).contains(&safe(&p.name)) {
                    let _ = writeln!(s, "hum {} {} {} 1500000 1500000 loud 100", every, p.at.0.max(0.0).round(), p.at.1.max(0.0).round());
                }
            }
        }
        for p in planes.iter().filter(|p| poured[p.net]) {
            let loud = n.nets[p.net].elec.unwrap_or_default().1;
            if loud > 0 {
                // A pour is heard on the layers beside it as well.
                let bits = (0..nl).filter(|k| k.abs_diff(p.layer) < 2).fold(0u32, |a, k| a | 1 << k);
                for i in filled(p) {
                    let _ = writeln!(s, "hum {} {} {} {} {} loud {}", bits, i.x, i.y, i.hw, i.hh, loud);
                }
            }
        }
    }
    for (layers, sh) in &keepouts {
        for b in blocks(sh, 100_000.0).0 {
            if let Some(i) = piece(&b, true, 0, *layers, 0) {
                line(&mut s, "item", &i, "");
            }
        }
    }
    // Outside the outline, unless the outline is its own box.
    if rings.len() > 1 || area_of(&rings[0]) < (bx1 - bx0) * (by1 - by0) - 1e6 {
        let mut v: Vec<Vec<P>> = rings.iter().map(|r| r.iter().map(|p| local(*p)).collect()).collect();
        v.push(sheet[0].clone());
        let grow = (edge - least_clr).max(0) as f64;
        for b in rows(&v, 100_000.0).0 {
            if b.x1 - b.x0 < 1.0 {
                continue;
            }
            if let Some(i) = piece(&Block { r: grow, ..b }, true, 0, every | VIA, 0) {
                line(&mut s, "item", &i, "");
            }
        }
    }
    text::write(to, &s)?;

    // ---- What the way back needs
    let stem = file.strip_suffix(".dsn").or_else(|| file.strip_suffix(".DSN")).unwrap_or(file);
    let mut m = vec![w("swiftroute-map"), Node::List(vec![w("name"), w(stem)]), Node::List(vec![w("resolution"), w(&res_unit), w(res_n)]), Node::List(vec![w("units"), w(lu), w(pu)])];
    if let Some(p) = pcb.get("parser") {
        m.push(p.clone());
    }
    for (k, n) in names.iter().enumerate() {
        m.push(Node::List(vec![w("layer"), w(&layer_names[k]), w(n)]));
    }
    m.extend(net_names.iter().map(|n| Node::List(vec![w("net"), w(n)])));
    m.extend(vias.iter().map(|v| Node::List(vec![w("via"), w(&v.0), w(v.1), w(v.2)])));
    let mut sent: Vec<&str> = vias.iter().map(|v| v.0.as_str()).collect();
    sent.extend(back.iter().filter(|b| b.is("via")).filter_map(|b| b.at(4)));
    sent.sort();
    sent.dedup();
    m.extend(sent.iter().filter_map(|v| stacks.get(v)).map(|s| s.node.clone()));
    m.extend(back.iter().map(|b| Node::List(vec![w("kept"), b.clone()])));
    m.push(place.clone());
    let mut t = String::from("(");
    for (k, n) in m.iter().enumerate() {
        t.push_str(if k == 0 { "" } else { "\n" });
        show(n, quote, &mut t);
    }
    t.push_str(")\n");
    text::write(&map_path(to), &t)?;

    let to_route = (1..=net_names.len()).filter(|n| {
        let mut groups: Vec<usize> = of_net[*n].iter().filter(|a| **a < np).map(|a| find(&mut lead, *a)).collect();
        groups.sort();
        groups.dedup();
        !poured[*n] && groups.len() > 1
    }).count();
    let mut out = format!(
        "wrote {}: {} parts, {} pads, {} nets ({} to route, {} poured), {} layers, pitch {} mm\n",
        to, place.all("component").map(|c| c.all("place").count()).sum::<usize>() - unplaced.len(), np, net_names.len(), to_route, poured.iter().filter(|p| **p).count(), nl, text::mm(pitch)
    );
    let _ = writeln!(out, "existing copper: {} pieces kept, {} to be routed anew (--keep {})", kept.len(), dropped, o.keep);
    let mut guessed = Vec::new();
    if edge_given.is_none() {
        guessed.push(format!("{} mm to the board's edge", text::mm(edge)));
    }
    if holes_given.is_none() {
        guessed.push(format!("{} mm between holes", text::mm(hole_clearance as i64)));
    }
    if unsized_holes > 0 {
        guessed.push(format!("{} drilled pads whose hole is as wide as the pad", unsized_holes));
    }
    if !guessed.is_empty() {
        let _ = writeln!(out, "guessed, since DSN doesn't say: {}", guessed.join("; "));
    }
    match (&extra, &needs) {
        (Some(x), Some(n)) => {
            let count = |f: &dyn Fn(&extra::Need) -> bool| n.nets.iter().filter(|e| f(e)).count();
            let _ = writeln!(out, "{}: {} nets with a current, {} noisy, {} sensitive; {} pairs, {} groups of equal length",
                x.path, count(&|e| !e.want.is_empty()), count(&|e| e.elec.is_some_and(|e| e.1 > 0)), count(&|e| e.elec.is_some_and(|e| e.2 > 0)), x.pairs.len(), x.matches.len());
            for (id, e) in n.nets.iter().enumerate().filter(|(_, e)| !e.want.is_empty()) {
                let _ = writeln!(out, "  {}: wants {} mm on {}{}{}", shown[id - 1], text::mm(e.want[0] as i64), names[0],
                    if nl > 2 { format!(", {} mm on {}", text::mm(e.want[1] as i64), names[1]) } else { String::new() },
                    if poured[id] { String::from(" (poured: the pour has to carry it)") } else { format!(", {} via{} side by side", e.elec.map_or(1, |e| e.3), if e.elec.map_or(1, |e| e.3) == 1 { "" } else { "s" }) });
            }
            for t in tuned.iter().filter(|t| t.widths.iter().any(|w| w.is_some())) {
                let c = &classes[class_of[t.net]];
                let _ = writeln!(out, "  {}: {} ohm{} takes {}", shown[t.net - 1], t.ohms, if t.gap.is_some() { " with its partner" } else { "" },
                    c.layer_width.iter().filter(|w| !plane_layers.contains(&w.0)).map(|w| format!("{} mm on {}", text::mm(even(w.1) as i64), names[w.0])).collect::<Vec<_>>().join(", "));
            }
            x.notes.iter().cloned().chain(x.unfilled()).for_each(|n| notes.push(n));
        }
        _ => {
            let _ = writeln!(out, "currents, noise, holes and rules that DSN can't carry: `swiftroute extra {}` writes a form for them (docs/EXTRA.md)", from);
        }
    }
    for n in notes {
        let _ = writeln!(out, "note: {}", n);
    }
    Ok(out)
}

/// A net with an impedance: its ohms, the gap to its partner, the distance of ground poured around it, in mm.
struct Tuned {
    net: usize,
    ohms: f64,
    gap: Option<f64>,
    near: f64,
    widths: Vec<Option<f64>>,
    stack: crate::ohms::Stack,
}

/// Track widths are halved, so they must be even; the odd nm goes to the wider side.
fn even(v: f64) -> u64 {
    let n = v.round() as u64;
    n + n % 2
}

fn windows_of(n: &Node, unit: f64) -> Result<Vec<Vec<P>>, String> {
    let mut out = Vec::new();
    for x in n.all("window") {
        for s in x.kids().iter().skip(1).filter(|s| !s.kids().is_empty()) {
            if let Some((_, Shape::Area(v, _))) = shape(s, unit)? {
                out.extend(v);
            }
        }
    }
    Ok(out)
}

/// KiCad and others name vias like `Via[0-3]_600:300_um`: the drill as a part of the width.
fn drill_in_name(name: &str) -> Option<f64> {
    let (a, b) = name.split_once(':')?;
    let d: String = a.chars().rev().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<Vec<_>>().into_iter().rev().collect();
    let h: String = b.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let f = h.parse::<f64>().ok()? / d.parse::<f64>().ok()?;
    (f > 0.05 && f < 0.98).then_some(f)
}

/// The same piece on several layers is one piece.
fn merge_layers(v: &mut Vec<Item>) {
    let mut out: Vec<Item> = Vec::new();
    for i in v.iter() {
        match out.iter_mut().find(|j| (j.x, j.y, j.hw, j.hh, j.r) == (i.x, i.y, i.hw, i.hh, i.r) && (j.layers | i.layers) & DRILL == 0) {
            Some(j) => j.layers |= i.layers,
            None => out.push(*i),
        }
    }
    *v = out;
}

fn map_path(board: &str) -> String {
    format!("{}.map", board)
}

/// Whether a board came from a DSN file, so its routes can go back as a session.
pub fn has_map(board: &str) -> bool {
    std::path::Path::new(&map_path(board)).exists()
}

/// Writes routes as a Specctra session, which the PCB program imports.
pub fn session(board: &str, routes: &str, to: &str) -> Result<String, String> {
    let path = map_path(board);
    let src = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return Err(format!("`{}` isn't there; `swiftroute import` writes it beside the board", path)),
    };
    let m = parse(&src)?;
    if !(m.is("swiftroute-map") || m.is("wend-map")) {
        return Err(format!("`{}` is not a map that `swiftroute import` wrote", path));
    }
    let quote = m.get("parser").and_then(|p| p.get("string_quote")).and_then(|q| q.at(1)).and_then(|q| q.chars().next()).unwrap_or('"');
    let q = |s: &str| quoted(s, quote);
    let res = m.get("resolution").ok_or("the map has no resolution")?;
    let (res_unit, res_n) = (res.need(1)?, res.number(2)?);
    let tick = unit_nm(res_unit)? / res_n;
    let num = |nm: f64| (nm / tick).round() as i64;
    let units = m.get("units").ok_or("the map has no units")?;
    let (lib_unit, place_unit) = (units.number(1)?, units.number(2)?);
    let layers: Vec<(&str, &str)> = m.all("layer").filter_map(|l| Some((l.at(1)?, l.at(2)?))).collect();
    let nets: Vec<&str> = m.all("net").filter_map(|n| n.at(1)).collect();
    let vias: Vec<(&str, i64, i64)> = m.all("via").filter_map(|v| Some((v.at(1)?, v.at(2)?.parse().ok()?, v.at(3)?.parse().ok()?))).collect();

    // Each net's tracks (layer, width, corners) and vias.
    type Run = (usize, i64, Vec<(i64, i64)>);
    let mut tracks: Vec<Vec<Run>> = vec![Vec::new(); nets.len() + 1];
    let mut holes: Vec<Vec<(&str, i64, i64)>> = vec![Vec::new(); nets.len() + 1];
    let int = |w: Option<&str>| -> Result<i64, String> { w.and_then(|w| w.parse::<f64>().ok()).map(|v| v as i64).ok_or_else(|| String::from("a number is missing")) };
    let mut track = |n: usize, l: usize, a: (i64, i64), b: (i64, i64), width: i64| {
        if let Some(last) = tracks[n].last_mut() {
            if last.0 == l && last.1 == width && last.2.last() == Some(&a) {
                last.2.push(b);
                return;
            }
        }
        tracks[n].push((l, width, vec![a, b]));
    };
    let stacks: Vec<&Node> = m.all("padstack").collect();
    for k in m.all("kept").filter_map(|k| k.kids().get(1)) {
        let n = int(k.at(1))? as usize;
        if n == 0 || n > nets.len() {
            continue;
        }
        if k.is("seg") {
            track(n, int(k.at(2))? as usize, (int(k.at(3))?, int(k.at(4))?), (int(k.at(5))?, int(k.at(6))?), int(k.at(7))?);
        } else if let Some(v) = stacks.iter().filter_map(|s| s.at(1)).find(|s| Some(*s) == k.at(4)) {
            holes[n].push((v, int(k.at(2))?, int(k.at(3))?));
        }
    }
    for line in text::lines(&text::read(routes)?) {
        let f: Vec<String> = line.words.iter().map(|x| text::string(x)).collect();
        let bad = |e: String| format!("{} line {}: {}", routes, line.number, e);
        let at = |k: usize| int(f.get(k).map(|s| s.as_str())).map_err(bad);
        if text::header(f[0].as_bytes(), "routes") {
            continue;
        }
        let n = at(1)? as usize;
        if n == 0 || n > nets.len() {
            return Err(bad(String::from("no such net; are these this board's routes?")));
        }
        if f[0] == "seg" {
            let l = layers.iter().position(|l| Some(l.0) == f.get(2).map(|s| s.as_str())).ok_or_else(|| bad(String::from("no such layer")))?;
            track(n, l, (at(3)?, at(4)?), (at(5)?, at(6)?), at(7)?);
        } else if f[0] == "via" {
            let (d, h) = (at(4)?, at(5)?);
            let v = vias.iter().find(|v| (v.1, v.2) == (d, h)).ok_or_else(|| bad(format!("the design has no via of {} and {} mm", text::mm(d), text::mm(h))))?;
            let p = (v.0, at(2)?, at(3)?);
            if !holes[n].contains(&p) {
                holes[n].push(p);
            }
        } else {
            return Err(bad(format!("unknown line `{}`", f[0])));
        }
    }

    let name = m.get("name").and_then(|n| n.at(1)).unwrap_or("board");
    let mut s = format!("(session {}\n  (base_design {})\n  (placement\n    (resolution {} {})\n", q(name), q(name), res_unit, res_n);
    if let Some(p) = m.get("placement") {
        for c in p.all("component") {
            let _ = writeln!(s, "    (component {}", q(c.at(1).unwrap_or("")));
            for x in c.all("place").filter(|x| x.at(3).is_some()) {
                let _ = writeln!(s, "      (place {} {} {} {} {})", q(x.need(1)?), num(x.number(2)? * place_unit), num(x.number(3)? * place_unit), x.at(4).unwrap_or("front"), x.at(5).unwrap_or("0"));
            }
            s.push_str("    )\n");
        }
    }
    let _ = write!(s, "  )\n  (was_is\n  )\n  (routes\n    (resolution {} {})\n    (parser", res_unit, res_n);
    for k in m.get("parser").map(|p| p.kids()).unwrap_or(&[]).iter().filter(|k| k.is("host_cad") || k.is("host_version")) {
        // These are quoted even when they needn't be: KiCad's reader wants them so.
        let _ = write!(s, "\n      ({} {}{}{})", k.at(0).unwrap_or(""), quote, k.words().join(" "), quote);
    }
    s.push_str("\n    )\n    (library_out\n");
    let sent: Vec<&str> = holes.iter().flatten().map(|h| h.0).collect();
    for p in stacks.iter().filter(|p| p.at(1).is_some_and(|n| sent.contains(&n))) {
        let u = unit_of(p, lib_unit)?;
        let _ = writeln!(s, "      (padstack {}", q(p.need(1)?));
        for x in p.all("shape").flat_map(|x| x.kids().iter().skip(1)).filter(|x| !x.kids().is_empty()) {
            let v: Vec<String> = x.numbers(2)?.iter().map(|v| num(v * u).to_string()).collect();
            let centre = if x.is("circle") && v.len() == 1 { " 0 0" } else { "" };
            let _ = writeln!(s, "        (shape\n          ({} {} {}{})\n        )", x.need(0)?, q(x.need(1)?), v.join(" "), centre);
        }
        s.push_str("        (attach off)\n      )\n");
    }
    s.push_str("    )\n    (network_out\n");
    let (mut nt, mut nv) = (0, 0);
    for n in 1..=nets.len() {
        if tracks[n].is_empty() && holes[n].is_empty() {
            continue;
        }
        let _ = writeln!(s, "      (net {}", q(nets[n - 1]));
        for (l, width, v) in &tracks[n] {
            let _ = writeln!(s, "        (wire\n          (path {} {}", q(layers.get(*l).ok_or("no such layer")?.1), num(*width as f64));
            for p in v {
                let _ = writeln!(s, "            {} {}", num(p.0 as f64), num(-p.1 as f64));
            }
            s.push_str("          )\n        )\n");
            nt += v.len() - 1;
        }
        for (ps, x, y) in &holes[n] {
            let _ = writeln!(s, "        (via {} {} {}\n        )", q(ps), num(*x as f64), num(-*y as f64));
            nv += 1;
        }
        s.push_str("      )\n");
    }
    s.push_str("    )\n  )\n)\n");
    text::write(to, &s)?;
    Ok(format!("wrote {}: {} track segments, {} vias", to, nt, nv))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(b: &[Block], p: P, slack: f64) -> bool {
        b.iter().any(|b| {
            let (dx, dy) = ((b.x0 - p.0).max(p.0 - b.x1).max(0.0), (b.y0 - p.1).max(p.1 - b.y1).max(0.0));
            dx.hypot(dy) <= b.r + slack
        })
    }

    /// Boxes meant to cover a shape must cover it; boxes meant to lie inside must not leave it.
    #[test]
    fn boxes_cover_and_stay_inside() {
        let star: Vec<P> = (0..10).map(|k| {
            let (a, r) = (k as f64 * std::f64::consts::PI / 5.0 + 0.2, if k % 2 == 0 { 900_000.0 } else { 350_000.0 });
            (1e6 + r * a.cos(), 1e6 + r * a.sin())
        }).collect();
        let tilted: Vec<P> = [(-4e5, -2e5), (4e5, -2e5), (4e5, 2e5), (-4e5, 2e5)].iter().map(|p| turned(*p, 33.0)).map(|p| (p.0 + 1e6, p.1 + 1e6)).collect();
        let hole = vec![(9e5, 9e5), (1.1e6, 9e5), (1.1e6, 1.1e6), (9e5, 1.1e6)];
        for o in [vec![star.clone()], vec![tilted], vec![star, hole]] {
            let (outer, inner) = blocks(&Shape::Area(o.clone(), 0.0), 50_000.0);
            for i in 0..200 {
                for j in 0..200 {
                    let p = (i as f64 * 10_007.0, j as f64 * 10_009.0);
                    if contains(&o, p) {
                        assert!(covered(&outer, p, 1.0), "{:?} is copper, but no box covers it", p);
                    } else {
                        assert!(!covered(&inner, p, -1.0), "{:?} is no copper, but a landing box holds it", p);
                    }
                }
            }
        }
    }

    #[test]
    fn a_pad_drawn_with_short_lines_is_one_piece() {
        let mut o = Vec::new();
        for (cx, cy, from) in [(4e5, 2e5, 0.0), (-4e5, 2e5, 90.0), (-4e5, -2e5, 180.0), (4e5, -2e5, 270.0)] {
            for k in 0..=6 {
                let t = turned((1e5, 0.0), from + k as f64 * 15.0);
                o.push((cx + t.0, cy + t.1));
            }
        }
        let b = rounded_rectangle(&o).unwrap();
        assert!((b.r - 1e5).abs() < 500.0 && (b.x1 - 4e5).abs() < 500.0 && (b.y1 - 2e5).abs() < 500.0, "{:?}", b);
        // An L is not a rectangle.
        assert_eq!(rounded_rectangle(&[(0.0, 0.0), (9e5, 0.0), (9e5, 3e5), (3e5, 3e5), (3e5, 9e5), (0.0, 9e5)]), None);
    }

    #[test]
    fn names_survive() {
        for n in ["A", "GND", "with blank", "~{RST}", "a(b)", "", "+3V3", "Net-(U1-Pad3)"] {
            let mut s = String::from("(net ");
            show(&w(n), '"', &mut s);
            s.push(')');
            assert_eq!(parse(&s).unwrap().at(1), Some(n), "{}", s);
        }
        assert_eq!(parse("(net \"U 1\"-\"2\")").unwrap().at(1), Some("U 1-2"));
        assert_eq!(parse("(a (string_quote ') (n 'x y'))").unwrap().get("n").unwrap().at(1), Some("x y"));
        assert_eq!(drill_in_name("Via[0-3]_600:300_um"), Some(0.5));
        assert_eq!(drill_in_name("VIA24"), None);
    }
}
