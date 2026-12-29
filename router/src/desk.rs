//! The agent's desk: look at a routed board and change it, without KiCad and without the
//! router's maps (docs/DESK.md). It works on two small files, BOARD.wb and ROUTES.wr.
//!
//!   swiftroute look BOARD.wb ROUTES.wr [--net N] [--box X0,Y0 X1,Y1] [--png F] [--px N] [--list]
//!   swiftroute edit BOARD.wb ROUTES.wr EDITS|- [--dry] [--rivals [--threads N]] [--net N --box ... --png F: a picture after]
//!   swiftroute verify BOARD.wb ROUTES.wr
//!
//! Every new piece of copper is tested with the checker's `fine` and `placed` against all the rest,
//! so a clean board stays clean. `auto` searches a cropped board that holds one net.

use crate::board::{self, Board, Terminal};
use crate::grid::Grid;
use crate::hints::Hints;
use crate::plot::Canvas;
use crate::route::{Params, Router, ROUTED};
use crate::text::{self, is, mm, string};
use swiftroute_check::{Item, COPPER, DRILL, VIA};

/// A straight track, or a via if `drill` is not 0 (then x2, y2 equal x1, y1 and w is its pad).
#[derive(Clone, Copy)]
pub struct Copper {
    pub net: u32,
    pub layer: usize,
    pub x1: u64,
    pub y1: u64,
    pub x2: u64,
    pub y2: u64,
    pub w: u64,
    pub drill: u64,
}

#[derive(Clone)]
pub struct Desk {
    pub copper: Vec<Copper>,
}

fn root(v: f64) -> f64 {
    v.sqrt()
}

/// Copper to copper, in nm; negative if they overlap.
fn gap(a: &Item, b: &Item) -> f64 {
    let dx = a.x.abs_diff(b.x).saturating_sub(a.hw + b.hw) as f64;
    let dy = a.y.abs_diff(b.y).saturating_sub(a.hh + b.hh) as f64;
    root(dx * dx + dy * dy) - (a.r + b.r) as f64
}

/// Slanted tracks are checked as boxes, this many to a grid step. A box is wider than the track by
/// up to 0.7 of its length, so shorter boxes let copper come closer, at more work.
const FINE: u64 = 4;

/// The checker's items of a piece of copper.
fn items(b: &Board, c: &Copper) -> Vec<Item> {
    let clr = b.class_of(c.net).clearance;
    if c.drill != 0 {
        let all = b.copper_mask() & COPPER;
        return vec![
            Item { net: c.net, layers: all | VIA, x: c.x1, y: c.y1, hw: 0, hh: 0, r: c.w / 2, clr: b.via_clearance(clr, c.w, c.drill) },
            Item { net: c.net, layers: DRILL, x: c.x1, y: c.y1, hw: 0, hh: 0, r: c.drill / 2, clr: b.hole_clearance },
        ];
    }
    let (dx, dy) = (c.x1.abs_diff(c.x2), c.y1.abs_diff(c.y2));
    let n = if dx == 0 || dy == 0 { 1 } else { ((dx.max(dy) * FINE + b.pitch - 1) / b.pitch).max(dx.max(dy).div_ceil(crate::escape::STEP)) };
    let at = |a: u64, z: u64, k: u64| if z >= a { a + (z - a) * k / n } else { a - (a - z) * k / n };
    let mut out = Vec::new();
    let mut k = 0;
    while k < n {
        let (xa, xb) = (at(c.x1, c.x2, k), at(c.x1, c.x2, k + 1));
        let (ya, yb) = (at(c.y1, c.y2, k), at(c.y1, c.y2, k + 1));
        let (sx, sy) = (xa.abs_diff(xb), ya.abs_diff(yb));
        out.push(Item {
            net: c.net,
            layers: 1 << c.layer,
            x: xa.min(xb) + sx / 2,
            y: ya.min(yb) + sy / 2,
            hw: sx / 2 + sx % 2,
            hh: sy / 2 + sy % 2,
            r: c.w / 2,
            clr,
        });
        k += 1;
    }
    out
}

/// A box around a piece, to rule most pairs out quickly.
fn bounds(c: &Copper) -> (u64, u64, u64, u64) {
    let r = c.w / 2;
    (c.x1.min(c.x2).saturating_sub(r), c.y1.min(c.y2).saturating_sub(r), c.x1.max(c.x2) + r, c.y1.max(c.y2) + r)
}

fn bounds_of(f: &Item) -> (u64, u64, u64, u64) {
    (f.x.saturating_sub(f.hw + f.r), f.y.saturating_sub(f.hh + f.r), f.x + f.hw + f.r, f.y + f.hh + f.r)
}

fn overlap(a: (u64, u64, u64, u64), b: (u64, u64, u64, u64), by: u64) -> bool {
    a.0 <= b.2 + by && b.0 <= a.2 + by && a.1 <= b.3 + by && b.1 <= a.3 + by
}

fn short(n: &str) -> &str {
    // "F.Cu" reads as "F", "In2.Cu" as "In2".
    n.strip_suffix(".Cu").unwrap_or(n)
}

/// Whether an end of one piece lies on the other, `slack` nm off its centre line at most.
/// KiCad joins copper by its ends; two round ends that merely overlap are a neck, not a joint.
fn linked(a: &Copper, b: &Copper, slack: Option<u64>) -> bool {
    if a.drill == 0 && b.drill == 0 && a.layer != b.layer {
        return false;
    }
    let on = |x: u64, y: u64, c: &Copper| -> bool {
        let (vx, vy) = (c.x2 as f64 - c.x1 as f64, c.y2 as f64 - c.y1 as f64);
        let (px, py) = (x as f64 - c.x1 as f64, y as f64 - c.y1 as f64);
        let len = vx * vx + vy * vy;
        let t = if len == 0.0 { 0.0 } else { ((px * vx + py * vy) / len).max(0.0).min(1.0) };
        let (dx, dy) = (px - t * vx, py - t * vy);
        root(dx * dx + dy * dy) <= slack.unwrap_or(c.w / 2) as f64
    };
    on(a.x1, a.y1, b) || on(a.x2, a.y2, b) || on(b.x1, b.y1, a) || on(b.x2, b.y2, a)
}

/// Whether a piece ends on a pad, or runs over its middle.
fn lands(c: &Copper, f: &Item) -> bool {
    if c.drill == 0 && f.layers & (1 << c.layer) == 0 {
        return false;
    }
    let inside = |x: u64, y: u64| {
        let (dx, dy) = (x.abs_diff(f.x).saturating_sub(f.hw) as f64, y.abs_diff(f.y).saturating_sub(f.hh) as f64);
        root(dx * dx + dy * dy) <= f.r as f64
    };
    inside(c.x1, c.y1) || inside(c.x2, c.y2) || linked(c, &Copper { x1: f.x, y1: f.y, x2: f.x, y2: f.y, w: 0, ..*c }, None)
}

pub fn load_routes(b: &Board, path: &str) -> Result<Desk, String> {
    let mut out = Vec::new();
    for line in text::lines(&text::read(path)?) {
        let w = &line.words;
        let bad = || format!("{} line {}: can't read it", path, line.number);
        let num = |k: usize| -> Result<i64, String> { text::int(w.get(k).ok_or_else(bad)?) };
        let net = if w.len() > 1 { text::nat(&w[1]).unwrap_or(0) as u32 } else { 0 };
        let x = |v: i64| (v - b.origin.0).max(0) as u64;
        let y = |v: i64| (v - b.origin.1).max(0) as u64;
        if is(&w[0], "seg") {
            let layer = b.layer_by_name(w.get(2).ok_or_else(bad)?).ok_or_else(bad)?;
            out.push(Copper { net, layer, x1: x(num(3)?), y1: y(num(4)?), x2: x(num(5)?), y2: y(num(6)?), w: num(7)? as u64, drill: 0 });
        } else if is(&w[0], "via") {
            let (px, py) = (x(num(2)?), y(num(3)?));
            // The same hole twice is one hole.
            if !out.iter().any(|o: &Copper| o.net == net && o.drill != 0 && (o.x1, o.y1) == (px, py)) {
                out.push(Copper { net, layer: 0, x1: px, y1: py, x2: px, y2: py, w: num(4)? as u64, drill: num(5)? as u64 });
            }
        } else if !text::header(&w[0], "routes") {
            return Err(bad());
        }
        if net == 0 && !text::header(&w[0], "routes") || net as usize >= b.nets.len() {
            return Err(format!("{} line {}: no such net; are these this board's routes?", path, line.number));
        }
    }
    Ok(Desk { copper: out })
}

impl Desk {
    pub fn save(&self, b: &Board) -> String {
        let mut s = String::from("swiftroute-routes 1\n");
        for c in &self.copper {
            let (x, y) = (c.x1 as i64 + b.origin.0, c.y1 as i64 + b.origin.1);
            if c.drill != 0 {
                s.push_str(&format!("via {} {} {} {} {}\n", c.net, x, y, c.w, c.drill));
            } else {
                s.push_str(&format!("seg {} {} {} {} {} {} {}\n", c.net, b.layers[c.layer].name, x, y, c.x2 as i64 + b.origin.0, c.y2 as i64 + b.origin.1, c.w));
            }
        }
        s
    }

    /// What a net is made of, sorted into groups that touch: indices into `fixed` (its pads and
    /// its other fixed copper) and into `copper`. Pads that a zone joins are one group.
    fn groups(&self, b: &Board, net: u32) -> Vec<(Vec<usize>, Vec<usize>)> {
        self.groups_by(b, net, None)
    }

    /// The same, with tracks joined only within `slack` nm of each other's centre lines.
    fn groups_by(&self, b: &Board, net: u32, slack: Option<u64>) -> Vec<(Vec<usize>, Vec<usize>)> {
        let mut what: Vec<(bool, usize)> = Vec::new();
        let mut its: Vec<Vec<Item>> = Vec::new();
        let mut boxes = Vec::new();
        let mut k = 0;
        while k < b.fixed.len() {
            if b.fixed[k].net == net && b.fixed[k].layers & COPPER != 0 {
                what.push((true, k));
                its.push(vec![b.fixed[k]]);
                boxes.push(bounds_of(&b.fixed[k]));
            }
            k += 1;
        }
        let mut k = 0;
        while k < self.copper.len() {
            if self.copper[k].net == net {
                what.push((false, k));
                its.push(items(b, &self.copper[k]));
                boxes.push(bounds(&self.copper[k]));
            }
            k += 1;
        }
        let n = what.len();
        let mut lead: Vec<usize> = (0..n).collect();
        fn find(lead: &mut Vec<usize>, mut a: usize) -> usize {
            while lead[a] != a {
                lead[a] = lead[lead[a]];
                a = lead[a];
            }
            a
        }
        // A poured net: whatever reaches a layer of its zone is joined there.
        let info = &b.nets[net as usize];
        let zones = if info.zones != 0 { info.zones } else if info.pour { b.copper_mask() } else { 0 };
        let mut hub = usize::MAX;
        let mut a = 0;
        while a < n {
            if zones != 0 && its[a].iter().any(|i| i.layers & zones & COPPER != 0) {
                if hub == usize::MAX {
                    hub = a;
                } else {
                    let (p, q) = (find(&mut lead, hub), find(&mut lead, a));
                    lead[p] = q;
                }
            }
            a += 1;
        }
        // Pads on one island are joined already.
        for t in &b.terminals {
            if t.net == net && t.items.len() > 1 {
                let first = what.iter().position(|w| *w == (true, t.items[0]));
                for i in &t.items[1..] {
                    if let (Some(p), Some(q)) = (first, what.iter().position(|w| *w == (true, *i))) {
                        let (p, q) = (find(&mut lead, p), find(&mut lead, q));
                        lead[p] = q;
                    }
                }
            }
        }
        let mut a = 0;
        while a < n {
            let mut c = a + 1;
            while c < n {
                if overlap(boxes[a], boxes[c], 0) && find(&mut lead, a) != find(&mut lead, c) {
                    let hit = match (what[a], what[c]) {
                        ((false, p), (false, q)) => linked(&self.copper[p], &self.copper[q], slack),
                        ((true, f), (false, p)) | ((false, p), (true, f)) => lands(&self.copper[p], &b.fixed[f]),
                        _ => its[a].iter().any(|i| its[c].iter().any(|j| swiftroute_check::touch(i, j))),
                    };
                    if hit {
                        let (p, q) = (find(&mut lead, a), find(&mut lead, c));
                        lead[p] = q;
                    }
                }
                c += 1;
            }
            a += 1;
        }
        let mut out: Vec<(usize, Vec<usize>, Vec<usize>)> = Vec::new();
        let mut a = 0;
        while a < n {
            let r = find(&mut lead, a);
            let at = match out.iter().position(|g| g.0 == r) {
                Some(p) => p,
                None => {
                    out.push((r, Vec::new(), Vec::new()));
                    out.len() - 1
                }
            };
            if what[a].0 {
                out[at].1.push(what[a].1);
            } else {
                out[at].2.push(what[a].1);
            }
            a += 1;
        }
        out.into_iter().map(|g| (g.1, g.2)).collect()
    }

    /// The points of a group that a new track would best start from.
    fn anchors(&self, b: &Board, g: &(Vec<usize>, Vec<usize>)) -> Vec<(u64, u64, String)> {
        let mut out = Vec::new();
        for &f in &g.0 {
            out.push((b.fixed[f].x, b.fixed[f].y, pin(b, f)));
        }
        for &c in &g.1 {
            let c = &self.copper[c];
            out.push((c.x1, c.y1, String::new()));
            out.push((c.x2, c.y2, String::new()));
        }
        out
    }

    /// The joins a net still lacks: its groups with pads, linked by the shortest gaps.
    fn missing(&self, b: &Board, net: u32) -> Vec<(u64, u64, String, u64, u64, String, u64)> {
        let mut gs: Vec<Vec<(u64, u64, String)>> = Vec::new();
        for g in self.groups(b, net) {
            if !g.0.is_empty() {
                gs.push(self.anchors(b, &g));
            }
        }
        let mut out = Vec::new();
        while gs.len() > 1 {
            let mut best = (f64::MAX, 0, 0, 0);
            let mut k = 1;
            while k < gs.len() {
                for (i, p) in gs[0].iter().enumerate() {
                    for (j, q) in gs[k].iter().enumerate() {
                        let (dx, dy) = (p.0.abs_diff(q.0) as f64, p.1.abs_diff(q.1) as f64);
                        let d = dx * dx + dy * dy;
                        if d < best.0 {
                            best = (d, k, i, j);
                        }
                    }
                }
                k += 1;
            }
            let mut other = gs.remove(best.1);
            let (p, q) = (gs[0][best.2].clone(), other[best.3].clone());
            out.push((p.0, p.1, p.2, q.0, q.1, q.2, root(best.0) as u64));
            gs[0].append(&mut other);
        }
        out
    }

    /// What stands in the way of new copper: up to `most` reasons, worst first.
    fn trouble(&self, b: &Board, c: &Copper, most: usize) -> Vec<String> {
        let mut out: Vec<(i64, String)> = Vec::new();
        if c.drill == 0 && b.layers[c.layer].plane {
            return vec![format!("{} is a plane: vias only", short(&b.layers[c.layer].name))];
        }
        let mine = items(b, c);
        let around = bounds(c);
        let mut against = |f: &Item, what: &dyn Fn() -> String| {
            let mut worst: Option<(f64, f64, &Item)> = None;
            for e in &mine {
                if !swiftroute_check::fine(e, f) {
                    let g = gap(e, f);
                    let need = e.clr.max(f.clr) as f64;
                    if worst.map_or(true, |w| need - g > w.1) {
                        worst = Some((g, need - g, e));
                    }
                }
            }
            if let Some((g, lack, e)) = worst {
                let (dx, dy) = (e.x as i64 - f.x as i64, e.y as i64 - f.y as i64);
                let (ex, ey) = (dx.unsigned_abs() as i64 - (e.hw + f.hw) as i64, dy.unsigned_abs() as i64 - (e.hh + f.hh) as i64);
                let to = if ex > ey { if dx > 0 { "right" } else { "left" } } else if dy > 0 { "down" } else { "up" };
                let lack = (lack as i64 / 1000 + 1) * 1000;
                let kind = if e.layers & DRILL != 0 && f.layers & DRILL != 0 { "drill to drill " } else { "" };
                out.push((
                    -lack,
                    format!("{}{} at {}: gap {}, needs {}; move {} {}", kind, what(), point(b, f.x, f.y), mm(g.max(0.0) as i64), mm(e.clr.max(f.clr) as i64), mm(lack), to),
                ));
            }
        };
        let mut k = 0;
        while k < b.fixed.len() {
            let f = &b.fixed[k];
            if f.net != c.net || f.layers & DRILL != 0 {
                if overlap(around, bounds_of(f), 2_000_000) {
                    against(f, &|| if f.net == 0 && b.pins[k].is_empty() { String::from("keepout, hole or edge") } else { if b.pins[k].is_empty() { format!("copper {}", b.nets[f.net as usize].name) } else { format!("pad {} {}", b.pins[k], b.nets[f.net as usize].name) } });
                }
            }
            k += 1;
        }
        for d in &self.copper {
            if (d.net != c.net || (d.drill != 0 && c.drill != 0 && (d.x1, d.y1) != (c.x1, c.y1))) && overlap(around, bounds(d), 2_000_000) {
                for f in &items(b, d) {
                    if d.net == c.net && f.layers & DRILL == 0 {
                        continue;
                    }
                    if f.layers != 0 {
                        against(f, &|| format!("{} {}{}", if d.drill != 0 { "via" } else { "track" }, b.nets[d.net as usize].name, if d.drill != 0 { String::new() } else { format!(" on {}", short(&b.layers[d.layer].name)) }));
                    }
                }
            }
        }
        for e in &mine {
            if e.layers & COPPER != 0 && !swiftroute_check::placed(&b.area, e) {
                out.push((-1_000_000_000, String::from("too near the board edge")));
                break;
            }
        }
        if c.drill == 0 {
            for &(layers, x, y, hw, hh) in &b.guards {
                // The centre line may touch the pour's edge, as the router's may, but not enter it.
                let slack = b.pitch;
                if layers & (1 << c.layer) != 0 && mine.iter().any(|e| e.x.abs_diff(x) + slack < hw + e.hw && e.y.abs_diff(y) + slack < hh + e.hh) {
                    out.push((-1, format!("it would cut a power pour on {} near {}", short(&b.layers[c.layer].name), point(b, x, y))));
                    break;
                }
            }
        }
        out.sort();
        // One line for each thing in the way, though a track is many boxes.
        let mut said: Vec<String> = Vec::new();
        for (_, t) in out {
            let head = t.split(" at ").next().unwrap_or("").to_string();
            if !said.iter().any(|s| s.split(" at ").next() == Some(&head[..])) {
                said.push(t);
            }
        }
        said.truncate(most);
        said
    }

    /// Whether a net has tracks on a layer that takes none now. Taken up, they couldn't go back.
    fn stuck(&self, b: &Board, net: u32) -> bool {
        self.copper.iter().any(|c| c.net == net && c.drill == 0 && b.layers[c.layer].plane)
    }

    /// Where a pad that isn't joined could leave its layer: spots for a via that a straight track
    /// reaches, and which nets would have to move. Few nets first, then near ones.
    fn escapes(&self, b: &Board, net: u32, x: u64, y: u64) -> Vec<(u64, u64, Vec<u32>)> {
        let f = match b.fixed.iter().find(|f| f.net == net && f.layers & COPPER != 0 && (f.x, f.y) == (x, y)) {
            Some(f) => *f,
            None => return Vec::new(),
        };
        let on: Vec<usize> = (0..b.layers.len()).filter(|&l| f.layers & (1 << l) != 0).collect();
        if on.len() != 1 {
            return Vec::new();
        }
        let class = b.class_of(net);
        let mut near: Vec<(u32, bool, Item)> = Vec::new();
        for g in &b.fixed {
            if overlap(bounds_of(g), (x, y, x, y), 4_000_000) {
                near.push((g.net, true, *g));
            }
        }
        for c in &self.copper {
            if overlap(bounds(c), (x, y, x, y), 4_000_000) {
                for i in items(b, c) {
                    near.push((c.net, b.nets[c.net as usize].pour, i));
                }
            }
        }
        let step = 100_000i64;
        let mut found: Vec<(usize, u64, Vec<u32>, u64, u64)> = Vec::new();
        let mut j = -25;
        while j <= 25 {
            let mut i = -25;
            while i <= 25 {
                let (px, py) = (x as i64 + i * step, y as i64 + j * step);
                i += 1;
                if px < 0 || py < 0 {
                    continue;
                }
                let (px, py) = (px as u64, py as u64);
                let far = root((px.abs_diff(x) as f64).powi(2) + (py.abs_diff(y) as f64).powi(2)) as u64;
                let via = Copper { net, layer: 0, x1: px, y1: py, x2: px, y2: py, w: class.via_d, drill: class.via_drill };
                let track = Copper { net, layer: on[0], x1: x, y1: y, x2: px, y2: py, w: class.width[on[0]], drill: 0 };
                let mut mine = items(b, &via);
                mine.extend(items(b, &track));
                if mine.iter().any(|e| e.layers & COPPER != 0 && !swiftroute_check::placed(&b.area, e)) {
                    continue;
                }
                let mut who: Vec<u32> = Vec::new();
                let mut wall = false;
                for (n, still, g) in &near {
                    if mine.iter().any(|e| !swiftroute_check::fine(e, g)) {
                        if *still || *n == net {
                            wall = true;
                            break;
                        }
                        if !who.contains(n) {
                            who.push(*n);
                        }
                    }
                }
                if !wall && who.len() < 5 {
                    who.sort_unstable();
                    // The nearest spot for each set of nets in the way.
                    match found.iter_mut().find(|q| q.2 == who) {
                        Some(q) => {
                            if far < q.1 {
                                *q = (q.0, far, who, px, py);
                            }
                        }
                        None => found.push((who.len(), far, who, px, py)),
                    }
                }
            }
            j += 1;
        }
        found.sort();
        found.truncate(4);
        found.into_iter().map(|q| (q.3, q.4, q.2)).collect()
    }

    /// Takes away copper of a net that no pad needs: every piece without which the same pads stay
    /// joined. Nets that carry current keep theirs, since their parallel ways are there for it.
    fn tidy(&mut self, b: &Board, net: u32) -> usize {
        let info = &b.nets[net as usize];
        if info.vias > 1 || !info.want.is_empty() || info.pour || self.stuck(b, net) {
            return 0;
        }
        // Only this net, to be quick.
        let mut own = Desk { copper: self.copper.iter().filter(|c| c.net == net).cloned().collect() };
        // Joints on the centre line, so that nothing is left hanging by its rim; if the net has
        // others, as hand-drawn ones do, then KiCad's rule.
        let pads = |slack| own.groups_by(b, net, slack).iter().filter(|g| !g.0.is_empty()).count();
        let slack = if pads(Some(1000)) == pads(None) { Some(1000) } else { None };
        let state = |d: &Desk| -> Vec<Vec<usize>> {
            let mut g: Vec<Vec<usize>> = d.groups_by(b, net, slack).into_iter().map(|g| g.0).filter(|g| !g.is_empty()).collect();
            g.sort();
            g
        };
        let whole = state(&own);
        let count = own.copper.len();
        let mut k = count;
        while k > 0 {
            k -= 1;
            let c = own.copper.remove(k);
            if state(&own) != whole {
                own.copper.insert(k, c);
            }
        }
        let gone = count - own.copper.len();
        if gone > 0 {
            self.copper.retain(|c| c.net != net);
            self.copper.append(&mut own.copper);
        }
        gone
    }

    /// Finds tracks for what some nets lack, all at once: they negotiate in a cropped board where
    /// everything else is a wall. `through`: leave other nets' tracks out of the walls, to learn
    /// which of them stand in the way.
    fn search(&self, b: &Board, nets: &[u32], o: &Auto, margin: u64, through: bool) -> Result<Vec<Copper>, String> {
        let mut gs: Vec<(u32, (Vec<usize>, Vec<usize>))> = Vec::new();
        for &n in nets {
            gs.extend(self.groups(b, n).into_iter().filter(|g| !g.0.is_empty()).map(|g| (n, g)));
        }
        let mut x0 = u64::MAX;
        let mut y0 = u64::MAX;
        let mut x1 = 0;
        let mut y1 = 0;
        let mut span = |x: u64, y: u64| {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        };
        for (_, g) in &gs {
            for (x, y, _) in self.anchors(b, g) {
                span(x, y);
            }
        }
        for &(x, y) in &o.by {
            span(x, y);
        }
        let mut area = b.area;
        area.x0 = area.x0.max(x0.saturating_sub(margin));
        area.y0 = area.y0.max(y0.saturating_sub(margin));
        area.x1 = area.x1.min(x1 + margin);
        area.y1 = area.y1.min(y1 + margin);
        if let Some(c) = o.within {
            area.x0 = area.x0.max(c.0);
            area.y0 = area.y0.max(c.1);
            area.x1 = area.x1.min(c.2);
            area.y1 = area.y1.min(c.3);
        }
        if area.x0 >= area.x1 || area.y0 >= area.y1 {
            return Err(String::from("the box leaves no room"));
        }
        // The small board: the same grid, and only these nets' classes, which set its size.
        let mut s = b.shell();
        s.area = area;
        let on = |a: u64, g: u64| if a <= g { g } else { g + (a - g + b.pitch - 1) / b.pitch * b.pitch };
        s.grid0 = (on(area.x0, b.grid0.0), on(area.y0, b.grid0.1));
        let mut used: Vec<usize> = Vec::new();
        for &n in nets {
            if !used.contains(&b.nets[n as usize].class) {
                used.push(b.nets[n as usize].class);
            }
        }
        s.classes = used.iter().map(|&k| b.classes[k].clone()).collect();
        for n in s.nets.iter_mut() {
            n.class = used.iter().position(|&k| k == n.class).unwrap_or(0);
        }
        if o.width != 0 {
            for c in s.classes.iter_mut() {
                for w in c.width.iter_mut() {
                    *w = o.width;
                }
            }
        }
        if !o.layers.is_empty() {
            let mut p = Vec::new();
            let mut l = 0;
            while l < b.layers.len() {
                p.push(if o.layers.contains(&l) { 100 } else { 20_000 });
                l += 1;
            }
            for &n in nets {
                s.nets[n as usize].price = p.clone();
            }
        }
        let window = (area.x0, area.y0, area.x1, area.y1);
        s.hums.retain(|h| overlap(window, (h.1.saturating_sub(h.3), h.2.saturating_sub(h.4), h.1 + h.3, h.2 + h.4), 2_000_000));
        let mut place = vec![usize::MAX; b.fixed.len()];
        let mut k = 0;
        while k < b.fixed.len() {
            if nets.contains(&b.fixed[k].net) || overlap(window, bounds_of(&b.fixed[k]), 2_000_000) {
                place[k] = s.fixed.len();
                s.fixed.push(b.fixed[k]);
            }
            k += 1;
        }
        let mut hard = Vec::new();
        for c in &self.copper {
            if nets.contains(&c.net) || !overlap(window, bounds(c), 2_000_000) {
                continue;
            }
            let i = items(b, c);
            let n = &b.nets[c.net as usize];
            for (level, minds) in [(n.loud, false), (n.soft, true)] {
                if level > 0 && c.drill == 0 {
                    for e in &i {
                        s.hums.push((e.layers, e.x, e.y, e.hw, e.hh, minds, level));
                    }
                }
            }
            if through {
                hard.extend(i);
            } else {
                s.fixed.extend(i);
            }
        }
        for (net, g) in &gs {
            let mut t = Vec::new();
            for &f in &g.0 {
                t.push(place[f]);
            }
            for &c in &g.1 {
                for i in items(b, &self.copper[c]) {
                    if i.layers & DRILL == 0 || i.layers & COPPER != 0 {
                        t.push(s.fixed.len());
                    }
                    s.fixed.push(i);
                }
            }
            s.terminals.push(Terminal { net: *net, items: t });
        }
        let mut p = Params::default();
        // Alone, a net can afford to look for the way with fewest vias; a crowd has to settle.
        let alone = nets.len() == 1;
        p.via_cost = if o.via != 0 { o.via } else if alone { 12_800 } else { 3200 };
        p.wrong_dir = if alone { 5 } else { 60 };
        let g = Grid::new(&s);
        let mut h = Hints::new();
        for &(x, y) in &o.by {
            let (i, j) = g.nearest(x, y);
            let mut l = 0;
            if let Some(&f) = o.layers.first() {
                l = f;
            }
            h.waypoints.push((nets[0], g.at(i, j, l) as u32));
        }
        let mut r = Router::new(s, p, h);
        if through {
            // Others' copper costs instead of blocking: the way found crosses as little as it can.
            for f in &hard {
                let (i0, j0, i1, j1) = r.g.span(f.x, f.y, f.hw, f.hh, f.r + f.clr + b.width(nets[0], 0) / 2);
                let mut l = 0;
                while l < r.g.nl {
                    if f.layers & (1 << l) != 0 {
                        let mut j = j0;
                        while j <= j1 {
                            let mut i = i0;
                            while i <= i1 {
                                let at = r.g.at(i, j, l);
                                r.extra[at] = 1500;
                                i += 1;
                            }
                            j += 1;
                        }
                    }
                    l += 1;
                }
            }
        }
        let order = r.order();
        let mut bad = r.iterate(&order);
        while !bad.is_empty() && r.iter < 80 && r.since_best < 15 && o.clock.elapsed().as_secs() < o.limit {
            bad = r.iterate(&order);
        }
        let mut fail = Vec::new();
        for &n in nets {
            let n = n as usize;
            if r.nets[n].terms.len() > 1 && (bad.contains(&n) || r.nets[n].status != ROUTED || !r.joins_all(n)) {
                let at = match r.clashes(n).first() {
                    Some(&c) => {
                        let (i, j, l) = r.g.ijl(c as usize);
                        let (x, y) = r.g.center(i, j);
                        format!(" ({} at {})", short(&b.layers[l].name), point(b, x, y))
                    }
                    None => String::new(),
                };
                fail.push(format!("{}{}", b.nets[n].name, at));
            }
        }
        if !fail.is_empty() {
            return Err(if nets.len() == 1 { String::from("no way through") } else { format!("no room for all of them together; left clashing: {}", fail.join(", ")) });
        }
        if !through {
            r.trim_vias(&order, 4, 2);
            r.widen(&order);
        }
        let mut out = Vec::new();
        let export = r.export();
        for line in text::lines(export.as_bytes()) {
            let w = &line.words;
            let v = |k: usize| text::int(&w[k]).unwrap_or(0);
            let (ox, oy) = b.origin;
            let net = if w.len() > 1 { v(1) as u32 } else { 0 };
            if !nets.contains(&net) {
                continue;
            }
            if is(&w[0], "seg") {
                out.push(Copper {
                    net,
                    layer: b.layer_by_name(&w[2]).unwrap_or(0),
                    x1: (v(3) - ox) as u64,
                    y1: (v(4) - oy) as u64,
                    x2: (v(5) - ox) as u64,
                    y2: (v(6) - oy) as u64,
                    w: v(7) as u64,
                    drill: 0,
                });
            } else if is(&w[0], "via") {
                let (x, y) = ((v(2) - ox) as u64, (v(3) - oy) as u64);
                out.push(Copper { net, layer: 0, x1: x, y1: y, x2: x, y2: y, w: v(4) as u64, drill: v(5) as u64 });
            }
        }
        Ok(out)
    }

    fn auto(&mut self, b: &Board, nets: &[u32], o: &Auto) -> Result<String, String> {
        let mut open = Vec::new();
        for &n in nets {
            if !self.missing(b, n).is_empty() {
                self.tidy(b, n);
                open.push(n);
            }
        }
        if open.is_empty() {
            return Ok(String::from("already joined"));
        }
        // A small window first, then a wide one, then the board.
        let mut why = String::new();
        for margin in [3_000_000u64, 12_000_000, 1_000_000_000] {
            match self.search(b, &open, o, margin, false) {
                Ok(new) => {
                    let mut said = Vec::new();
                    for c in &new {
                        let t = self.trouble(b, c, 1);
                        if !t.is_empty() {
                            return Err(format!("found a way, but {}", t[0]));
                        }
                    }
                    for &n in &open {
                        let len: f64 = new.iter().filter(|c| c.net == n).map(|c| root((c.x1.abs_diff(c.x2) as f64).powi(2) + (c.y1.abs_diff(c.y2) as f64).powi(2))).sum();
                        let vias = new.iter().filter(|c| c.net == n && c.drill != 0).count();
                        said.push(format!("{} {} mm {} via{}", b.nets[n as usize].name, mm(len as i64 / 100_000 * 100_000).trim_end_matches('0').trim_end_matches('.'), vias, if vias == 1 { "" } else { "s" }));
                    }
                    self.copper.extend(new);
                    return Ok(said.join(", "));
                }
                Err(e) => why = e,
            }
            // A crowd that has no room in a wide window won't find it across the board.
            if o.within.is_some() || (open.len() > 1 && margin > 3_000_000) {
                break;
            }
        }
        if open.len() > 1 {
            return Err(why);
        }
        let net = open[0];
        let who = self.blockers(b, net, o);
        if who.is_empty() {
            return Err(why);
        }
        let names: Vec<String> = who.iter().map(|w| w.1.clone()).collect();
        Err(format!("no free way; the cheapest crosses {}", names.join(", ")))
    }

    /// The nets that the cheapest way for `net` runs into, and where.
    fn blockers(&self, b: &Board, net: u32, o: &Auto) -> Vec<(u32, String)> {
        let mut who: Vec<(u32, String)> = Vec::new();
        if let Ok(new) = self.search(b, &[net], o, 12_000_000, true) {
            for c in &new {
                let mine = items(b, c);
                for d in &self.copper {
                    if d.net != net && overlap(bounds(c), bounds(d), 1_000_000) && !who.iter().any(|w| w.0 == d.net) {
                        for f in items(b, d) {
                            if mine.iter().any(|e| !swiftroute_check::fine(e, &f)) {
                                let on = if d.drill != 0 { String::from("via") } else { String::from(short(&b.layers[d.layer].name)) };
                                who.push((d.net, format!("{} ({} at {})", b.nets[d.net as usize].name, on, point(b, f.x, f.y))));
                                break;
                            }
                        }
                    }
                }
            }
        }
        who
    }

    /// The nets with tracks or vias close to the pads a net has still to join: nearest first, big
    /// nets left out.
    fn crowd(&self, b: &Board, net: u32, o: &Auto) -> Vec<u32> {
        let mut near: Vec<(u64, u32)> = Vec::new();
        for j in self.missing(b, net) {
            for (x, y) in [(j.0, j.1), (j.3, j.4)] {
                let tip = Item { net: 0, layers: COPPER, x, y, hw: 0, hh: 0, r: 0, clr: 0 };
                for c in &self.copper {
                    let big = b.terminals.iter().filter(|t| t.net == c.net).count() > 8;
                    if c.net == net || big || self.stuck(b, c.net) || b.nets[c.net as usize].pour || o.keep.contains(&c.net) || !overlap(bounds(c), (x, y, x, y), 2_000_000) {
                        continue;
                    }
                    let g = items(b, c).iter().map(|i| gap(&tip, i).max(0.0) as u64).min().unwrap_or(u64::MAX);
                    if g < 1_500_000 {
                        match near.iter_mut().find(|n| n.1 == c.net) {
                            Some(n) => n.0 = n.0.min(g),
                            None => near.push((g, c.net)),
                        }
                    }
                }
            }
        }
        near.sort_unstable();
        near.into_iter().map(|n| n.1).collect()
    }

    /// Joins a net by moving others: whoever blocks its cheapest way is taken up, and all of them
    /// are routed together. If that fails, whoever blocks those comes in too. All or nothing.
    fn push(&mut self, b: &Board, net: u32, o: &Auto, most: usize) -> Result<String, String> {
        let start = self.clone();
        // Who may move, likeliest first: what bars the way out of its pads, what crowds
        // them, then what lies on its way.
        let mut who: Vec<u32> = Vec::new();
        let mut first = Vec::new();
        for j in self.missing(b, net) {
            for (x, y) in [(j.0, j.1), (j.3, j.4)] {
                if let Some(q) = self.escapes(b, net, x, y).into_iter().next() {
                    first.extend(q.2);
                }
            }
        }
        for m in first.into_iter().chain(self.crowd(b, net, o)) {
            if !who.contains(&m) && !o.keep.contains(&m) && !self.stuck(b, m) {
                who.push(m);
            }
        }
        for (m, _) in self.blockers(b, net, o) {
            if !who.contains(&m) && !o.keep.contains(&m) && !self.stuck(b, m) && !b.nets[m as usize].pour {
                who.push(m);
            }
        }
        who.truncate(most);
        let mut set = vec![net];
        let mut why = String::from("nothing near it may move");
        // Few at first: each net taken up has to find its way again.
        let mut many = 2.min(who.len());
        while many > 0 {
            set = vec![net];
            set.extend_from_slice(&who[..many]);
            self.copper = start.copper.iter().filter(|c| !who[..many].contains(&c.net)).cloned().collect();
            match self.auto(b, &set, o) {
                Ok(t) => return Ok(t),
                Err(t) => why = t,
            }
            if o.clock.elapsed().as_secs() >= o.limit {
                why.push_str("; out of time, `limit=30` allows more");
                break;
            }
            if many == who.len() {
                break;
            }
            many = (many + if many < 6 { 1 } else { 2 }).min(who.len());
        }
        *self = start;
        let names: Vec<&str> = set[1..].iter().map(|&n| &b.nets[n as usize].name[..]).collect();
        Err(format!("{} (tried moving {})", why, names.join(", ")))
    }
}

/// Options of an `auto` line.
struct Auto {
    width: u64,
    via: u64,
    layers: Vec<usize>,
    by: Vec<(u64, u64)>,
    within: Option<(u64, u64, u64, u64)>,
    push: usize,
    keep: Vec<u32>,
    /// Seconds after which the line gives up, and since when.
    limit: u64,
    clock: std::time::Instant,
}

fn pin(b: &Board, f: usize) -> String {
    if b.pins[f].is_empty() { format!("pad@{}", point(b, b.fixed[f].x, b.fixed[f].y)) } else { b.pins[f].clone() }
}

/// A place in KiCad's millimetres, without idle zeros.
fn point(b: &Board, x: u64, y: u64) -> String {
    let f = |v: i64| {
        let s = mm(v);
        String::from(s.trim_end_matches('0').trim_end_matches('.'))
    };
    format!("{},{}", f(x as i64 + b.origin.0), f(y as i64 + b.origin.1))
}

fn layer_of(b: &Board, w: &[u8]) -> Option<usize> {
    let t = string(w);
    b.layers.iter().position(|l| l.name == t || short(&l.name) == t)
}

fn pair(b: &Board, w: &str) -> Result<(u64, u64), String> {
    let mut it = w.split(',');
    if let (Some(x), Some(y), None) = (it.next(), it.next(), it.next()) {
        let x = text::parse_mm(x.as_bytes())? - b.origin.0;
        let y = text::parse_mm(y.as_bytes())? - b.origin.1;
        if x < 0 || y < 0 || x > 1_000_000_000 || y > 1_000_000_000 {
            return Err(format!("`{}` is off the board", w));
        }
        return Ok((x as u64, y as u64));
    }
    Err(format!("`{}` is not a point (x,y in mm, or a pad such as U1.4)", w))
}

/// A point of an edit: x,y or a pad's name, with the pad's index. A name that several pads of the
/// net share means the one nearest `from`.
fn place(b: &Board, net: u32, w: &[u8], from: Option<(u64, u64)>) -> Result<(u64, u64, Option<usize>), String> {
    let t = string(w);
    let mut best: Option<(u64, usize)> = None;
    let mut other = 0;
    for (k, p) in b.pins.iter().enumerate() {
        if *p == t {
            if b.fixed[k].net != net {
                other = b.fixed[k].net;
                continue;
            }
            let d = from.map_or(0, |f| f.0.abs_diff(b.fixed[k].x) + f.1.abs_diff(b.fixed[k].y));
            if best.map_or(true, |q| d < q.0) {
                best = Some((d, k));
            }
        }
    }
    if let Some((_, k)) = best {
        return Ok((b.fixed[k].x, b.fixed[k].y, Some(k)));
    }
    if other != 0 {
        return Err(format!("pad {} is on net {}", t, b.nets[other as usize].name));
    }
    let (x, y) = pair(b, &t)?;
    let on = (0..b.fixed.len()).find(|&k| b.fixed[k].net == net && b.fixed[k].layers & COPPER != 0 && {
        let f = &b.fixed[k];
        f.x.abs_diff(x) <= f.hw + f.r && f.y.abs_diff(y) <= f.hh + f.r
    });
    Ok((x, y, on))
}

/// `wire NET [w=MM] POINT [LAYER] POINT ... LAYER POINT ...`: a via goes in where the layer changes.
fn wire(b: &Board, net: u32, w: &[Vec<u8>]) -> Result<Vec<Copper>, String> {
    let class = b.class_of(net);
    let mut width = 0;
    let mut layer: Option<usize> = None;
    let mut last: Option<(u64, u64, Option<usize>)> = None;
    let mut out: Vec<Copper> = Vec::new();
    let via = |x, y| Copper { net, layer: 0, x1: x, y1: y, x2: x, y2: y, w: class.via_d, drill: class.via_drill };
    for t in w {
        let s = string(t);
        if let Some(v) = s.strip_prefix("w=") {
            width = text::parse_mm(v.as_bytes())?.max(0) as u64;
        } else if let Some(l) = layer_of(b, t) {
            if let (Some(p), Some(was)) = (last, layer) {
                if was != l {
                    out.push(via(p.0, p.1));
                }
            } else if let Some((x, y, Some(f))) = last {
                // Leaving a pad on a layer it isn't on.
                if b.fixed[f].layers & (1 << l) == 0 {
                    out.push(via(x, y));
                }
            }
            layer = Some(l);
        } else {
            let p = place(b, net, t, last.map(|p| (p.0, p.1)))?;
            if let Some(q) = last {
                let l = match layer {
                    Some(l) => l,
                    None => {
                        let l = q.2.and_then(|f| (0..b.layers.len()).find(|&l| b.fixed[f].layers & (1 << l) != 0));
                        layer = l;
                        l.ok_or_else(|| String::from("name the layer before the second point"))?
                    }
                };
                if (q.0, q.1) != (p.0, p.1) {
                    out.push(Copper { net, layer: l, x1: q.0, y1: q.1, x2: p.0, y2: p.1, w: if width != 0 { width } else { class.width[l] }, drill: 0 });
                }
            }
            last = Some(p);
        }
    }
    if let (Some((x, y, Some(f))), Some(l)) = (last, layer) {
        if b.fixed[f].layers & (1 << l) == 0 {
            out.push(via(x, y));
        }
    }
    if out.is_empty() {
        return Err(String::from("a wire needs at least two points"));
    }
    Ok(out)
}

fn key<'a>(s: &'a str, k: &str) -> Option<&'a str> {
    s.strip_prefix(k).and_then(|r| r.strip_prefix('='))
}

fn boxed(b: &Board, v: &str) -> Result<(u64, u64, u64, u64), String> {
    let mut p = Vec::new();
    for t in v.split(',') {
        p.push(text::parse_mm(t.as_bytes())?);
    }
    if p.len() != 4 {
        return Err(String::from("a box is x0,y0,x1,y1 in mm"));
    }
    // What lies off the board is cut off.
    let x = |v: i64| (v - b.origin.0).max(0) as u64;
    let y = |v: i64| (v - b.origin.1).max(0) as u64;
    Ok((x(p[0].min(p[2])), y(p[1].min(p[3])), x(p[0].max(p[2])), y(p[1].max(p[3]))))
}

/// Marks the part of a refused `auto` that stays.
const KEPT: &str = "kept ";

/// One edit. Says what it did, or why not; on an error the desk may be half changed.
fn one(b: &Board, d: &mut Desk, w: &[Vec<u8>]) -> Result<String, String> {
    let cmd = &w[0];
    let net = |k: usize| -> Result<u32, String> {
        let n = w.get(k).ok_or_else(|| String::from("name a net"))?;
        b.net_by_name(n).ok_or_else(|| format!("no net `{}`", string(n)))
    };
    if is(cmd, "wire") || is(cmd, "via") {
        let n = net(1)?;
        let new = if is(cmd, "wire") {
            wire(b, n, &w[2..])?
        } else {
            let c = b.class_of(n);
            let mut out = Vec::new();
            for t in &w[2..] {
                let p = place(b, n, t, None)?;
                out.push(Copper { net: n, layer: 0, x1: p.0, y1: p.1, x2: p.0, y2: p.1, w: c.via_d, drill: c.via_drill });
            }
            out
        };
        let mut bad = Vec::new();
        for c in &new {
            for t in d.trouble(b, c, 3) {
                let what = if c.drill != 0 { format!("via {}", point(b, c.x1, c.y1)) } else { format!("{} {}>{}", short(&b.layers[c.layer].name), point(b, c.x1, c.y1), point(b, c.x2, c.y2)) };
                bad.push(format!("{}: {}", what, t));
            }
        }
        if !bad.is_empty() {
            bad.truncate(6);
            return Err(bad.join("\n      "));
        }
        for c in new {
            // A via where the net has one already would only be drilled twice.
            let twice = c.drill != 0 && d.copper.iter().any(|o| o.net == c.net && o.drill != 0 && (o.x1, o.y1) == (c.x1, c.y1));
            if !twice {
                d.copper.push(c);
            }
        }
        Ok(String::new())
    } else if is(cmd, "auto") || is(cmd, "reroute") {
        // `reroute`: take the nets up first; all of them must come back.
        let again = is(cmd, "reroute");
        let mut o = Auto { width: 0, via: 0, layers: Vec::new(), by: Vec::new(), within: None, push: 0, keep: Vec::new(), limit: 10, clock: std::time::Instant::now() };
        let mut nets = Vec::new();
        for t in &w[1..] {
            let s = string(t);
            if let Some(v) = key(&s, "w") {
                o.width = text::parse_mm(v.as_bytes())?.max(0) as u64;
            } else if let Some(v) = key(&s, "via") {
                o.via = text::nat(v.as_bytes())?;
            } else if let Some(v) = key(&s, "box") {
                o.within = Some(boxed(b, v)?);
            } else if let Some(v) = key(&s, "by") {
                o.by.push(pair(b, v)?);
            } else if let Some(v) = key(&s, "limit") {
                o.limit = text::nat(v.as_bytes())?;
            } else if let Some(v) = key(&s, "push") {
                o.push = text::nat(v.as_bytes())? as usize;
            } else if let Some(v) = key(&s, "keep") {
                for n in v.split(',') {
                    o.keep.push(b.net_by_name(n.as_bytes()).ok_or_else(|| format!("no net `{}`", n))?);
                }
            } else if let Some(v) = key(&s, "layers") {
                for l in v.split(',') {
                    o.layers.push(layer_of(b, l.as_bytes()).ok_or_else(|| format!("no layer `{}`", l))?);
                }
            } else if s == "*" {
                let mut n = 1;
                while n < b.nets.len() {
                    if !d.missing(b, n as u32).is_empty() {
                        nets.push(n as u32);
                    }
                    n += 1;
                }
            } else {
                nets.push(b.net_by_name(t).ok_or_else(|| format!("no net `{}`", s))?);
            }
        }
        if nets.is_empty() {
            return Err(String::from("no such net is open"));
        }
        if again {
            if let Some(&n) = nets.iter().find(|&&n| d.stuck(b, n)) {
                return Err(format!("{} has tracks on a plane layer; taken up, they couldn't go back", b.nets[n as usize].name));
            }
            d.copper.retain(|c| !nets.contains(&c.net));
        }
        // Together first. If they don't all fit, one by one, to join what can be.
        let start = d.clone();
        let why = match d.auto(b, &nets, &o) {
            Ok(t) => return Ok(t),
            Err(t) => t,
        };
        *d = start;
        o.clock = std::time::Instant::now();
        if nets.len() == 1 || again {
            return if nets.len() == 1 && o.push > 0 { d.push(b, nets[0], &o, o.push) } else { Err(why) };
        }
        let (mut good, mut bad) = (Vec::new(), Vec::new());
        for &n in &nets {
            o.clock = std::time::Instant::now(); // the limit is for each net
            let r = match d.auto(b, &[n], &o) {
                Err(_) if o.push > 0 => d.push(b, n, &o, o.push),
                r => r,
            };
            match r {
                Ok(t) => good.push(t),
                Err(t) => bad.push(format!("{}: {}", b.nets[n as usize].name, t)),
            }
        }
        if bad.is_empty() {
            return Ok(good.join(", "));
        }
        let kept = if good.is_empty() { String::from("none") } else { good.join(", ") };
        Err(format!("{}\n      one by one: {}{}\n      open: {}", why, if good.is_empty() { "" } else { KEPT }, kept, bad.join("\n      open: ")))
    } else if is(cmd, "del") {
        let mut who = Vec::new();
        let mut within = None;
        let mut at = None;
        for t in &w[1..] {
            let s = string(t);
            if let Some(v) = key(&s, "box") {
                within = Some(boxed(b, v)?);
            } else if let Some(v) = key(&s, "at") {
                at = Some(pair(b, v)?);
            } else {
                who.push(b.net_by_name(t).ok_or_else(|| format!("no net `{}`; del takes nets, box=x0,y0,x1,y1 and at=x,y", s))?);
            }
        }
        if who.is_empty() {
            return Err(String::from("name a net"));
        }
        if let Some(&n) = who.iter().find(|&&n| d.stuck(b, n)) {
            return Err(format!("{} has tracks on a plane layer; taken up, they couldn't go back", b.nets[n as usize].name));
        }
        let before = d.copper.len();
        let mut cut = 0;
        if let Some((x, y)) = at {
            let tip = Item { net: 0, layers: COPPER, x, y, hw: 0, hh: 0, r: 0, clr: 0 };
            let mut best = (f64::MAX, usize::MAX);
            for (k, c) in d.copper.iter().enumerate() {
                if who.contains(&c.net) {
                    for i in items(b, c) {
                        let g = gap(&tip, &i);
                        if g < best.0 {
                            best = (g, k);
                        }
                    }
                }
            }
            if best.0 > 500_000.0 {
                return Err(String::from("nothing of it within 0.5 mm"));
            }
            d.copper.remove(best.1);
        } else if let Some(q) = within {
            let mut out = Vec::new();
            for c in &d.copper {
                if !who.contains(&c.net) {
                    out.push(*c);
                } else if c.drill != 0 {
                    if c.x1 < q.0 || c.x1 > q.2 || c.y1 < q.1 || c.y1 > q.3 {
                        out.push(*c);
                    } else {
                        cut += 1;
                    }
                } else {
                    // What lies outside the box stays, cut at its edge.
                    let (dx, dy) = (c.x2 as f64 - c.x1 as f64, c.y2 as f64 - c.y1 as f64);
                    let (mut t0, mut t1) = (0.0f64, 1.0f64);
                    for (p, d, lo, hi) in [(c.x1 as f64, dx, q.0 as f64, q.2 as f64), (c.y1 as f64, dy, q.1 as f64, q.3 as f64)] {
                        if d == 0.0 {
                            if p < lo || p > hi {
                                t1 = -1.0;
                            }
                        } else {
                            let (a, z) = ((lo - p) / d, (hi - p) / d);
                            t0 = t0.max(a.min(z));
                            t1 = t1.min(a.max(z));
                        }
                    }
                    if t0 >= t1 {
                        out.push(*c);
                        continue;
                    }
                    cut += 1;
                    let at = |t: f64| ((c.x1 as f64 + dx * t) as u64, (c.y1 as f64 + dy * t) as u64);
                    if t0 > 0.0 {
                        let (x, y) = at(t0);
                        out.push(Copper { x2: x, y2: y, ..*c });
                    }
                    if t1 < 1.0 {
                        let (x, y) = at(t1);
                        out.push(Copper { x1: x, y1: y, ..*c });
                    }
                }
            }
            d.copper = out;
        } else {
            d.copper.retain(|c| {
                !who.contains(&c.net)
            });
        }
        let gone = if cut > 0 { cut } else { before.saturating_sub(d.copper.len()) };
        if gone == 0 { Err(String::from("nothing there to delete")) } else { Ok(format!("{} pieces", gone)) }
    } else if is(cmd, "width") {
        let n = net(1)?;
        let v = text::parse_mm(w.get(2).ok_or_else(|| String::from("width NET MM [box=...]"))?)?.max(0) as u64;
        let within = match w.get(3) {
            Some(t) => Some(boxed(b, key(&string(t), "box").ok_or_else(|| String::from("width NET MM [box=...]"))?)?),
            None => None,
        };
        let (mut done, mut kept) = (0, Vec::new());
        let mut k = 0;
        while k < d.copper.len() {
            let c = d.copper[k];
            if c.net == n && c.drill == 0 && within.map_or(true, |q| overlap(bounds(&c), q, 0)) {
                let mut c = c;
                c.w = v;
                let t = d.trouble(b, &c, 1);
                if t.is_empty() {
                    d.copper[k] = c;
                    done += 1;
                } else {
                    kept.push(format!("{} {}: {}", short(&b.layers[c.layer].name), point(b, c.x1, c.y1), t[0]));
                }
            }
            k += 1;
        }
        let more = if kept.is_empty() { String::new() } else { format!(", {} kept their width, e.g. {}", kept.len(), kept[0]) };
        if done == 0 { Err(format!("no piece could change{}", more)) } else { Ok(format!("{} pieces{}", done, more)) }
    } else if is(cmd, "tidy") {
        let who: Vec<u32> = if w.get(1).map_or(false, |t| is(t, "*")) { (1..b.nets.len() as u32).collect() } else { vec![net(1)?] };
        let vias = d.copper.iter().filter(|c| c.drill != 0).count();
        let mut gone = 0;
        for n in who {
            gone += d.tidy(b, n);
        }
        Ok(format!("removed {} loose pieces, {} of them vias", gone, vias - d.copper.iter().filter(|c| c.drill != 0).count()))
    } else {
        Err(format!("`{}`? The edits are wire, auto, reroute, del, via, width, tidy, and groups in {{ }}", string(cmd)))
    }
}

/// Everything still to do, in a few lines.
fn todo(b: &Board, d: &Desk, most: usize) -> (usize, String) {
    let mut s = String::new();
    let mut nets = 0;
    let mut n = 1;
    while n < b.nets.len() {
        let m = d.missing(b, n as u32);
        if !m.is_empty() {
            nets += 1;
            if nets <= most {
                s.push_str(&format!("  {}:", b.nets[n].name));
                for (k, j) in m.iter().enumerate() {
                    if k == 4 {
                        s.push_str(&format!(" and {} more", m.len() - 4));
                        break;
                    }
                    let end = |x, y, t: &String| if t.is_empty() { format!("track@{}", point(b, x, y)) } else if t.starts_with("pad@") { t.clone() } else { format!("{}@{}", t, point(b, x, y)) };
                    s.push_str(&format!("{} {} -> {} ({} mm)", if k > 0 { "," } else { "" }, end(j.0, j.1, &j.2), end(j.3, j.4, &j.5), mm(j.6 as i64)));
                }
                s.push_str("\n");
            }
        }
        n += 1;
    }
    if nets > most {
        s.push_str(&format!("  and {} more nets\n", nets - most));
    }
    (nets, s)
}

/// Applies a list of edits. Each line stands alone; lines in { } stand or fall together.
fn apply(b: &Board, d: &mut Desk, all: &[text::Line]) -> (usize, usize, String) {
    let mut said = String::new();
    let (mut done, mut refused) = (0, 0);
    let mut k = 0;
    while k < all.len() {
        let mut end = k + 1;
        let group = is(&all[k].words[0], "{");
        if group {
            while end < all.len() && !is(&all[end].words[0], "}") {
                end += 1;
            }
        }
        let body = if group { &all[k + 1..end.min(all.len())] } else { &all[k..end] };
        let before = d.clone();
        let mut notes = String::new();
        let mut bad = false;
        for line in body {
            let start = d.clone();
            // In a group that has failed already, only look for more mistakes; don't search.
            if group && bad && (is(&line.words[0], "auto") || is(&line.words[0], "reroute")) {
                continue;
            }
            match one(b, d, &line.words) {
                Ok(t) => {
                    if !t.is_empty() {
                        notes.push_str(&format!("ok {}: {}\n", line.number, t));
                    }
                    done += 1;
                }
                Err(t) => {
                    let part = !group && is(&line.words[0], "auto") && t.contains(KEPT);
                    notes.push_str(&format!("{} {}: {}\n", if part { "PART" } else { "NO" }, line.number, t));
                    refused += 1;
                    bad = true;
                    // A lone `auto` keeps the nets it did join; anything else goes back.
                    if group || !is(&line.words[0], "auto") {
                        *d = start;
                    }
                }
            }
        }
        if group {
            if bad {
                *d = before;
                notes.push_str(&format!("   group at line {} undone\n", all[k].number));
            }
            end += 1;
        }
        said.push_str(&notes);
        k = end;
    }
    (done, refused, said)
}

/// Tries each group (or lone line) by itself, all from the same start, `threads` at a time. Says how
/// each did in a line, and keeps the best: fewest nets open, then fewest vias.
fn rivals(b: &Board, d: &mut Desk, all: &[text::Line], threads: usize) -> (usize, usize, String) {
    let mut plans: Vec<(usize, usize)> = Vec::new();
    let mut k = 0;
    while k < all.len() {
        let mut end = k + 1;
        if is(&all[k].words[0], "{") {
            while end < all.len() && !is(&all[end - 1].words[0], "}") {
                end += 1;
            }
        }
        plans.push((k, end));
        k = end;
    }
    let count = |d: &Desk| -> (usize, usize) { ((1..b.nets.len()).filter(|&n| !d.missing(b, n as u32).is_empty()).count(), d.copper.iter().filter(|c| c.drill != 0).count()) };
    let start = d.clone();
    let mut done: Vec<(usize, (usize, usize), bool, String, Desk)> = Vec::new();
    for some in plans.chunks(threads.max(1)) {
        std::thread::scope(|s| {
            let hands: Vec<_> = some
                .iter()
                .map(|&(k, end)| {
                    let mut mine = start.clone();
                    s.spawn(move || {
                        let (_, refused, said) = apply(b, &mut mine, &all[k..end]);
                        let score = count(&mine);
                        (all[k].number, score, refused == 0 || said.contains("PART "), said, mine)
                    })
                })
                .collect();
            for h in hands {
                if let Ok(r) = h.join() {
                    done.push(r);
                }
            }
        });
    }
    let was = count(&start);
    let mut out = format!("start: {} open, {} vias\n", was.0, was.1);
    let mut best: Option<usize> = None;
    let (mut good, mut bad) = (0, 0);
    for (i, r) in done.iter().enumerate() {
        if r.2 {
            good += 1;
            out.push_str(&format!("plan at line {}: {} open, {} vias\n", r.0, (r.1).0, (r.1).1));
            if r.1 < was && best.map_or(true, |k| r.1 < done[k].1) {
                best = Some(i);
            }
        } else {
            bad += 1;
            // The first reason, in short; the rest is noise when there are many plans.
            let why: Vec<&str> = said_no(&r.3);
            out.push_str(&format!("plan at line {}: {}\n", r.0, why.join(" / ")));
        }
    }
    match best {
        Some(i) => {
            out.push_str(&format!("best: the plan at line {}\n", done[i].0));
            *d = done.swap_remove(i).4;
        }
        None => out.push_str("none is better than the start\n"),
    }
    (good, bad, out)
}

fn said_no(said: &str) -> Vec<&str> {
    said.lines().filter(|l| l.starts_with("NO ") || l.trim_start().starts_with("open: ")).take(2).map(|l| l.trim()).collect()
}

/// Holds ROUTES.wr while it changes, so that agents who share it take turns.
struct Hold(String);

impl Hold {
    fn new(path: &str) -> Result<Hold, String> {
        let dir = format!("{}.lock", path);
        let mut k = 0;
        while std::fs::create_dir(&dir).is_err() {
            k += 1;
            if k > 1500 {
                return Err(format!("{} has been locked for 30 s; if no agent is using it, remove that directory", dir));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Ok(Hold(dir))
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn edit(b: &Board, routes: &str, edits: &str, dry: bool, threads: Option<usize>) -> Result<i32, String> {
    let bytes = if edits == "-" {
        let mut v = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut v).map_err(|_| String::from("cannot read the edits"))?;
        v
    } else {
        text::read(edits)?
    };
    let hold = if dry { None } else { Some(Hold::new(routes)?) };
    let mut d = load_routes(b, routes)?;
    let all = text::lines(&bytes);
    let (done, refused, said) = match threads {
        Some(n) => rivals(b, &mut d, &all, n),
        None => apply(b, &mut d, &all),
    };
    if !dry && (done > 0 || said.contains("PART ")) {
        let new = format!("{}.new", routes);
        text::write(&new, &d.save(b))?;
        std::fs::rename(&new, routes).map_err(|_| format!("cannot write `{}`", routes))?;
    }
    drop(hold);
    print!("{}", said);
    let (left, list) = todo(b, &d, 12);
    println!("{}{} done, {} refused; {} vias; {} nets still to join{}", if dry { "dry run: " } else { "" }, done, refused, d.copper.iter().filter(|c| c.drill != 0).count(), left, if left > 0 { ":" } else { "" });
    print!("{}", list);
    Ok(if refused > 0 { 4 } else { 0 })
}

fn verify(b: &Board, d: &Desk) -> i32 {
    let mut all = Vec::new();
    for c in &d.copper {
        all.extend(items(b, c));
    }
    let clean = swiftroute_check::clean(&b.area, &b.fixed, &all);
    println!("clearance {}, {} pieces", if clean { "clean" } else { "NOT CLEAN" }, d.copper.len());
    if !clean {
        let mut n = 0;
        for (k, c) in d.copper.iter().enumerate() {
            let mut rest = Desk { copper: d.copper.clone() };
            rest.copper.remove(k);
            for t in rest.trouble(b, c, 1) {
                if t.contains("is a plane") {
                    continue;
                }
                if n < 20 {
                    println!("  {} {}: {}", b.nets[c.net as usize].name, point(b, c.x1, c.y1), t);
                }
                n += 1;
            }
        }
    }
    let (left, list) = todo(b, d, 40);
    println!("{} nets still to join", left);
    print!("{}", list);
    if clean { if left == 0 { 0 } else { 4 } } else { 2 }
}

// ---- Pictures

const WHITE: u8 = 0;
const BLACK: u8 = 1;
const BLOCKED: u8 = 2;
const VIA_OK: u8 = 3;
const RULE: u8 = 4;
const TARGET: u8 = 5;
const OWN: u8 = 6;
const PAD: u8 = 7;
const HOLE: u8 = 8;
const LAYERS: u8 = 10;
const COLOURS: [(u8, u8, u8); 6] = [(214, 60, 50), (150, 90, 200), (20, 150, 90), (40, 95, 215), (200, 130, 0), (0, 150, 170)];

struct View {
    x0: f64,
    y0: f64,
    scale: f64, // nm a pixel
    left: i64,
    top: i64,
    w: i64,
    h: i64,
}

impl View {
    fn x(&self, x: u64) -> i64 {
        self.left + ((x as f64 - self.x0) / self.scale) as i64
    }

    fn y(&self, y: u64) -> i64 {
        self.top + ((y as f64 - self.y0) / self.scale) as i64
    }

    /// A dashed line, kept inside the panel.
    fn dashes(&self, c: &mut Canvas, xa: u64, ya: u64, xb: u64, yb: u64) {
        let (x0, y0, x1, y1) = (self.x(xa), self.y(ya), self.x(xb), self.y(yb));
        let n = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
        let mut k = 0;
        while k <= n {
            let (x, y) = (x0 + (x1 - x0) * k / n, y0 + (y1 - y0) * k / n);
            if (k / 6) % 2 == 0 && x > self.left && y > self.top && x < self.left + self.w - 1 && y < self.top + self.h - 1 {
                c.fill(x - 1, y - 1, x, y, TARGET);
            }
            k += 1;
        }
    }

    /// Paints an item grown by `more`.
    fn item(&self, c: &mut Canvas, f: &Item, more: f64, colour: u8) {
        let r = f.r as f64 + more;
        let (cx, cy) = ((f.x as f64 - self.x0) / self.scale, (f.y as f64 - self.y0) / self.scale);
        let (hw, hh, r) = (f.hw as f64 / self.scale, f.hh as f64 / self.scale, (r / self.scale).max(0.6));
        let mut y = ((cy - hh - r).floor() as i64).max(0);
        while y <= (cy + hh + r) as i64 && y < self.h {
            let dy = ((y as f64 + 0.5 - cy).abs() - hh).max(0.0);
            if dy <= r {
                let e = hw + root(r * r - dy * dy);
                let a = ((cx - e + 0.5).floor() as i64).max(0);
                let z = ((cx + e - 0.5).floor() as i64).min(self.w - 1);
                if a <= z {
                    c.fill(self.left + a, self.top + y, self.left + z, self.top + y, colour);
                }
            }
            y += 1;
        }
    }
}

/// One panel. `layer`: only that layer, with where `net` may run; None: all layers together.
fn panel(b: &Board, d: &Desk, c: &mut Canvas, v: &View, layer: Option<usize>, net: u32, size: i64) {
    let window = (v.x0 as u64, v.y0 as u64, (v.x0 + v.w as f64 * v.scale) as u64, (v.y0 + v.h as f64 * v.scale) as u64);
    let seen = |q: (u64, u64, u64, u64)| overlap(window, q, 1_000_000);
    let on = |layers: u32| layer.map_or(layers & COPPER != 0, |l| layers & (1 << l) != 0);
    c.fill(v.left, v.top, v.left + v.w - 1, v.top + v.h - 1, WHITE);
    if net != 0 {
        if let Some(l) = layer {
            let class = b.class_of(net);
            let half = class.width[l] as f64 / 2.0;
            let vr = class.via_d as f64 / 2.0;
            // Green where a via fits, then white-minus: grey where not even a track does. So paint
            // the via's walls white over green, and the track's walls grey over that.
            c.fill(v.left, v.top, v.left + v.w - 1, v.top + v.h - 1, VIA_OK);
            let mut every: Vec<Item> = Vec::new();
            for f in &b.fixed {
                if seen(bounds_of(f)) {
                    every.push(*f);
                }
            }
            for t in &d.copper {
                if seen(bounds(t)) {
                    every.extend(items(b, t));
                }
            }
            for f in &every {
                let clr = class.clearance.max(f.clr) as f64;
                if f.layers & DRILL != 0 {
                    v.item(c, f, class.via_drill as f64 / 2.0 + b.hole_clearance.max(f.clr) as f64, WHITE);
                }
                if f.net != net && f.layers & (COPPER | VIA) != 0 {
                    v.item(c, f, clr + vr, WHITE);
                }
            }
            for f in &every {
                if f.net != net && f.layers & (1 << l) != 0 {
                    v.item(c, f, class.clearance.max(f.clr) as f64 + half, BLOCKED);
                }
            }
            for &(layers, x, y, hw, hh) in &b.guards {
                let g = Item { net: 0, layers, x, y, hw, hh, r: 0, clr: 0 };
                if layers & (1 << l) != 0 && seen(bounds_of(&g)) {
                    v.item(c, &g, half, BLOCKED);
                }
            }
            if b.layers[l].plane {
                c.fill(v.left, v.top, v.left + v.w - 1, v.top + v.h - 1, BLOCKED);
            }
            // The board's edge.
            let e = [
                (0.0, 0.0, b.area.x0 as f64 + half, 1e12),
                (b.area.x1 as f64 - half, 0.0, 1e12, 1e12),
                (0.0, 0.0, 1e12, b.area.y0 as f64 + half),
                (0.0, b.area.y1 as f64 - half, 1e12, 1e12),
            ];
            for q in &e {
                let px = |a: f64, o: f64, n: i64| (((a - o) / v.scale) as i64).max(-1).min(n);
                let (a, z) = (px(q.0, v.x0, v.w), px(q.2, v.x0, v.w));
                let (t, u) = (px(q.1, v.y0, v.h), px(q.3, v.y0, v.h));
                if z > 0 && u > 0 && a < v.w && t < v.h {
                    c.fill(v.left + a.max(0), v.top + t.max(0), v.left + (z - 1).min(v.w - 1), v.top + (u - 1).min(v.h - 1), BLOCKED);
                }
            }
        }
    }
    // Rules every so many millimetres.
    let mut step = 1i64;
    for s in [1, 2, 5, 10, 20, 50] {
        step = s;
        if s as f64 * 1e6 / v.scale >= 70.0 {
            break;
        }
    }
    let nm = step * 1_000_000;
    let mut k = (v.x0 as i64 + b.origin.0) / nm;
    let mut marks: Vec<(bool, i64, i64)> = Vec::new();
    loop {
        let at = k * nm - b.origin.0;
        if at as f64 > v.x0 + v.w as f64 * v.scale {
            break;
        }
        if at as f64 >= v.x0 {
            marks.push((true, v.x(at as u64), k * step));
        }
        k += 1;
    }
    let mut k = (v.y0 as i64 + b.origin.1) / nm;
    loop {
        let at = k * nm - b.origin.1;
        if at as f64 > v.y0 + v.h as f64 * v.scale {
            break;
        }
        if at as f64 >= v.y0 {
            marks.push((false, v.y(at as u64), k * step));
        }
        k += 1;
    }
    for &(across, p, _) in &marks {
        if across { c.fill(p, v.top, p, v.top + v.h - 1, RULE) } else { c.fill(v.left, p, v.left + v.w - 1, p, RULE) }
    }
    // Pads, tracks from the bottom layer up, vias.
    for (k, f) in b.fixed.iter().enumerate() {
        if f.layers & COPPER != 0 && on(f.layers) && seen(bounds_of(f)) {
            let own = net != 0 && f.net == net;
            v.item(c, f, 0.0, if f.net == 0 && b.pins[k].is_empty() { BLOCKED } else if own { TARGET } else { PAD });
        }
    }
    let mut l = b.layers.len();
    while l > 0 {
        l -= 1;
        for t in &d.copper {
            if t.drill == 0 && t.layer == l && on(1 << l) && seen(bounds(t)) {
                let colour = if net != 0 && t.net == net { OWN } else { LAYERS + (l % 6) as u8 };
                let i = Item { net: 0, layers: 1, x: 0, y: 0, hw: 0, hh: 0, r: t.w / 2, clr: 0 };
                if t.x1 != t.x2 && t.y1 != t.y2 {
                    let n = (t.x1.abs_diff(t.x2).max(t.y1.abs_diff(t.y2)) as f64 / v.scale) as i64 + 1;
                    let mut k = 0;
                    while k <= n {
                        let q = |a: u64, z: u64| (a as i64 + (z as i64 - a as i64) * k / n) as u64;
                        v.item(c, &Item { x: q(t.x1, t.x2), y: q(t.y1, t.y2), ..i }, 0.0, colour);
                        k += 1;
                    }
                } else {
                    for i in items(b, t) {
                        v.item(c, &i, 0.0, colour);
                    }
                }
            }
        }
    }
    for t in &d.copper {
        if t.drill != 0 && seen(bounds(t)) {
            let i = items(b, t);
            v.item(c, &i[0], 0.0, if net != 0 && t.net == net { OWN } else { HOLE });
            v.item(c, &i[1], 0.0, WHITE);
        }
    }
    // What is still to join.
    let mut n = 1;
    while n < b.nets.len() {
        if net == 0 || n as u32 == net {
            for j in d.missing(b, n as u32) {
                v.dashes(c, j.0, j.1, j.3, j.4);
            }
        }
        n += 1;
    }
    // Names: pads, then one for each track long enough, none on top of another.
    let mut taken: Vec<(i64, i64, i64, i64)> = Vec::new();
    let mut label = |c: &mut Canvas, x: i64, y: i64, t: &str, s: i64, colour: u8, back: u8| {
        let w = Canvas::text_width(t, s);
        let (x, y) = (x - w / 2, y - 4 * s);
        let q = (x - 2, y - 2, x + w + 2, y + 8 * s + 2);
        if q.0 < v.left || q.1 < v.top || q.2 > v.left + v.w || q.3 > v.top + v.h || taken.iter().any(|o| q.0 < o.2 && o.0 < q.2 && q.1 < o.3 && o.1 < q.3) {
            return;
        }
        taken.push(q);
        c.text(x, y, s, t, colour, Some(back));
    };
    for pass in 0..2 {
        for (k, f) in b.fixed.iter().enumerate() {
            if !b.pins[k].is_empty() && on(f.layers) && seen(bounds_of(f)) {
                let own = net != 0 && f.net == net;
                if own == (pass == 0) {
                    let room = (2 * (f.hw + f.r)) as f64 / v.scale;
                    if own || room > 14.0 {
                        // On the pad if it covers little of it, else just above.
                        let high = ((f.hh + f.r) as f64 / v.scale) as i64;
                        let up = if room < Canvas::text_width(&b.pins[k], size) as f64 * 0.8 && high < 14 * size { high + 5 * size } else { 0 };
                        label(c, v.x(f.x), v.y(f.y) - up, &b.pins[k], size, if own { WHITE } else { BLACK }, if own { TARGET } else { PAD });
                    }
                }
            }
        }
    }
    let mut named: Vec<(u32, usize)> = Vec::new();
    let mut order: Vec<&Copper> = d.copper.iter().filter(|t| t.drill == 0 && on(1 << t.layer) && seen(bounds(t))).collect();
    order.sort_by_key(|t| u64::MAX - (t.x1.abs_diff(t.x2) + t.y1.abs_diff(t.y2)));
    for t in order {
        let name = &b.nets[t.net as usize].name;
        let mid = |a: u64, z: u64, lo: f64, n: i64| ((a.min(z) as f64).max(lo) + (a.max(z) as f64).min(lo + n as f64 * v.scale)) / 2.0;
        let (x, y) = (mid(t.x1, t.x2, v.x0, v.w), mid(t.y1, t.y2, v.y0, v.h));
        let long = (t.x1.abs_diff(t.x2).max(t.y1.abs_diff(t.y2))) as f64 / v.scale;
        if long > 24.0 && !named.contains(&(t.net, t.layer)) && x > 0.0 && y > 0.0 {
            named.push((t.net, t.layer));
            label(c, v.x(x as u64), v.y(y as u64), name, size, if t.net == net { OWN } else { LAYERS + (t.layer % 6) as u8 }, WHITE);
        }
    }
    for &(across, p, k) in &marks {
        let t = format!("{}", k);
        if across {
            c.text(p - Canvas::text_width(&t, 2) / 2, v.top - 18, 2, &t, BLACK, None);
        } else {
            c.text(v.left - 4 - Canvas::text_width(&t, 2), p - 7, 2, &t, BLACK, None);
        }
    }
}

struct Look {
    net: u32,
    window: Option<(u64, u64, u64, u64)>,
    png: String,
    px: i64,
    list: bool,
}

fn look(b: &Board, d: &Desk, o: &Look) -> Result<i32, String> {
    let (left, list) = todo(b, d, 12);
    let names: Vec<String> = b.layers.iter().map(|l| format!("{}{}", short(&l.name), if l.plane { " (plane)" } else { "" })).collect();
    let (x1, y1) = (b.area.x1 + b.area.x0, b.area.y1 + b.area.y0);
    println!("board {} to {} mm; layers {}; {} vias; {} nets still to join{}", point(b, 0, 0), point(b, x1, y1), names.join(", "), d.copper.iter().filter(|c| c.drill != 0).count(), left, if left > 0 { ":" } else { "" });
    print!("{}", list);
    // The window: as asked, or around the net's gaps, or the board.
    let q = match o.window {
        Some(q) => q,
        None if o.net != 0 => {
            let mut q = (u64::MAX, u64::MAX, 0, 0);
            let mut grow = |x: u64, y: u64| q = (q.0.min(x), q.1.min(y), q.2.max(x), q.3.max(y));
            let gaps = d.missing(b, o.net);
            for j in &gaps {
                grow(j.0, j.1);
                grow(j.3, j.4);
            }
            if gaps.is_empty() {
                for f in b.fixed.iter().filter(|f| f.net == o.net) {
                    grow(f.x, f.y);
                }
            }
            (q.0.saturating_sub(3_000_000), q.1.saturating_sub(3_000_000), q.2 + 3_000_000, q.3 + 3_000_000)
        }
        None => (0, 0, x1, y1),
    };
    let q = (q.0, q.1, q.2.min(x1 + 500_000), q.3.min(y1 + 500_000));
    if q.0 >= q.2 || q.1 >= q.3 {
        return Err(String::from("that box holds nothing of the board"));
    }
    if o.net != 0 {
        let c = b.class_of(o.net);
        println!("{}: track {} mm, clearance {}, via {}/{}", b.nets[o.net as usize].name, mm(c.width[0] as i64), mm(c.clearance as i64), mm(c.via_d as i64), mm(c.via_drill as i64));
        let mut told: Vec<(u64, u64)> = Vec::new();
        for j in d.missing(b, o.net) {
            for (x, y, t) in [(j.0, j.1, &j.2), (j.3, j.4, &j.5)] {
                if !t.is_empty() && !told.contains(&(x, y)) && told.len() < 6 {
                    told.push((x, y));
                    let e: Vec<String> = d
                        .escapes(b, o.net, x, y)
                        .iter()
                        .map(|q| {
                            let names: Vec<&str> = q.2.iter().map(|&n| &b.nets[n as usize].name[..]).collect();
                            let what = match names.len() {
                                0 => String::from("is free"),
                                1 => format!("if {} moves", names[0]),
                                _ => format!("if {} move", names.join(", ")),
                            };
                            format!("via {} {}", point(b, q.0, q.1), what)
                        })
                        .collect();
                    if !e.is_empty() {
                        println!("  ways out of {}: {}", t, e.join("; "));
                    }
                }
            }
        }
    }
    if o.list {
        // Pads in the window: name, layer, middle, size, net. Then the copper, net by net, as
        // chains of points.
        let mut pads = Vec::new();
        for (k, f) in b.fixed.iter().enumerate() {
            if !b.pins[k].is_empty() && overlap(bounds_of(f), q, 0) {
                let l = (0..b.layers.len()).filter(|&l| f.layers & (1 << l) != 0).count();
                let on = if l > 1 { "all" } else { short(&b.layers[(0..b.layers.len()).find(|&l| f.layers & (1 << l) != 0).unwrap_or(0)].name) };
                let size = |h: u64| String::from(mm((2 * (h + f.r)) as i64).trim_end_matches('0').trim_end_matches('.'));
                pads.push(format!("{} {} {} {}x{} {}", b.pins[k], on, point(b, f.x, f.y), size(f.hw), size(f.hh), if f.net == 0 { "-" } else { &b.nets[f.net as usize].name }));
            }
        }
        println!("pads: {}", pads.join("; "));
        println!("classes: {}", b.classes.iter().map(|c| format!("{} w{} clearance {} via {}/{}", c.name, mm(c.width[0] as i64), mm(c.clearance as i64), mm(c.via_d as i64), mm(c.via_drill as i64))).collect::<Vec<_>>().join("; "));
        let mut n = 1;
        while n < b.nets.len() {
            let mut s = String::new();
            let mut last: Option<&Copper> = None;
            for c in d.copper.iter().filter(|c| c.net == n as u32 && overlap(bounds(c), q, 0)) {
                let next = match last {
                    Some(p) => c.drill == 0 && p.drill == 0 && p.layer == c.layer && p.w == c.w && (p.x2, p.y2) == (c.x1, c.y1),
                    None => false,
                };
                if next {
                    s.push_str(&format!(" {}", point(b, c.x2, c.y2)));
                } else if c.drill != 0 {
                    s.push_str(&format!(" | via {}", point(b, c.x1, c.y1)));
                } else {
                    s.push_str(&format!(" | {} w{} {} {}", short(&b.layers[c.layer].name), mm(c.w as i64).trim_end_matches('0'), point(b, c.x1, c.y1), point(b, c.x2, c.y2)));
                }
                last = Some(c);
            }
            if !s.is_empty() {
                println!("{}{}", b.nets[n].name, s);
            }
            n += 1;
        }
    }
    if o.png.is_empty() {
        return Ok(0);
    }
    let mut show: Vec<Option<usize>> = Vec::new();
    if o.net != 0 {
        for (l, y) in b.layers.iter().enumerate() {
            if !y.plane || d.copper.iter().any(|c| c.drill == 0 && c.layer == l && overlap(bounds(c), q, 0)) {
                show.push(Some(l));
            }
        }
    } else {
        show.push(None);
    }
    let mut palette = vec![(255, 255, 255), (20, 20, 20), (196, 196, 200), (205, 240, 205), (222, 222, 228), (225, 0, 150), (0, 125, 60), (225, 185, 90), (110, 110, 120), (245, 245, 235)];
    palette.extend_from_slice(&COLOURS);
    let (w, h) = ((q.2 - q.0) as f64, (q.3 - q.1) as f64);
    // Panels side by side or stacked, whichever shows the window larger in px by px.
    let n = show.len() as i64;
    let (mut cols, mut scale) = (1, f64::MAX);
    for k in 1..=n {
        let rows = (n + k - 1) / k;
        let s = (w / ((o.px / k - 60) as f64)).max(h / ((o.px / rows - 50) as f64));
        if s < scale {
            scale = s;
            cols = k;
        }
    }
    let (pw, ph) = ((w / scale) as i64, (h / scale) as i64);
    let rows = (n + cols - 1) / cols;
    let mut c = Canvas::new((cols * (pw + 60)) as usize, (rows * (ph + 50)) as usize, palette);
    for (k, l) in show.iter().enumerate() {
        let (cx, cy) = (k as i64 % cols * (pw + 60) + 50, k as i64 / cols * (ph + 50) + 44);
        let v = View { x0: q.0 as f64, y0: q.1 as f64, scale, left: cx, top: cy, w: pw, h: ph };
        let title = match l {
            Some(l) => format!("{} for {}", short(&b.layers[*l].name), b.nets[o.net as usize].name),
            None => String::from("all layers:"),
        };
        c.text(cx, cy - 40, 2, &title, l.map_or(BLACK, |l| LAYERS + (l % 6) as u8), None);
        if l.is_none() {
            let mut x = cx + Canvas::text_width(&title, 2) + 12;
            for (k, y) in b.layers.iter().enumerate() {
                c.text(x, cy - 40, 2, short(&y.name), LAYERS + (k % 6) as u8, None);
                x += Canvas::text_width(short(&y.name), 2) + 14;
            }
        }
        panel(b, d, &mut c, &v, *l, o.net, if scale < 40_000.0 { 2 } else { 1 });
    }
    std::fs::write(&o.png, c.png()).map_err(|_| format!("cannot write `{}`", o.png))?;
    println!("{}: {}x{}, {} mm a pixel. {}", o.png, c.w, c.h, mm(scale as i64), if o.net != 0 {
        "One panel a layer. Green: a track or a via of this net may be centred here; white: a track only; grey: neither. Magenta: its pads, dashed: what to join. Dark green: its copper"
    } else {
        "Magenta dashes: still to join"
    });
    Ok(0)
}

/// `swiftroute look|edit|verify`. None if the command is another one.
pub fn main(args: &Vec<String>) -> Option<Result<i32, String>> {
    let cmd = args.get(1)?;
    if cmd != "look" && cmd != "edit" && cmd != "verify" {
        return None;
    }
    Some(run(cmd, args))
}

fn run(cmd: &str, args: &Vec<String>) -> Result<i32, String> {
    if args.len() < 4 {
        return Err(format!("swiftroute {} BOARD.wb ROUTES.wr ...", cmd));
    }
    let b = board::load(&args[2])?;
    let mut words = Vec::new();
    let mut o = Look { net: 0, window: None, png: String::new(), px: 1400, list: false };
    let mut dry = false;
    let mut rival: Option<usize> = None;
    let mut k = 4;
    while k < args.len() {
        let next = |k: usize| args.get(k + 1).cloned().ok_or_else(|| format!("{} needs a value", args[k]));
        if args[k] == "--net" {
            let n = next(k)?;
            o.net = b.net_by_name(n.as_bytes()).ok_or_else(|| format!("no net `{}`", n))?;
            k += 1;
        } else if args[k] == "--box" {
            // Two points, or all four numbers in one word.
            let a = next(k)?;
            if a.split(',').count() == 4 {
                o.window = Some(boxed(&b, &a)?);
                k += 1;
            } else {
                o.window = Some(boxed(&b, &format!("{},{}", a, next(k + 1)?))?);
                k += 2;
            }
        } else if args[k] == "--png" {
            o.png = next(k)?;
            k += 1;
        } else if args[k] == "--px" {
            o.px = (text::nat(next(k)?.as_bytes())? as i64).max(300).min(4000);
            k += 1;
        } else if args[k] == "--list" {
            o.list = true;
        } else if args[k] == "--rivals" {
            rival = Some(rival.unwrap_or(1));
        } else if args[k] == "--threads" {
            rival = Some(text::nat(next(k)?.as_bytes())?.min(16) as usize);
            k += 1;
        } else if args[k] == "--dry" {
            dry = true;
        } else {
            words.push(args[k].clone());
        }
        k += 1;
    }
    if cmd == "edit" {
        let e = words.first().ok_or_else(|| String::from("name the file of edits, or - for standard input"))?;
        let code = edit(&b, &args[3], e, dry, rival)?;
        if !o.png.is_empty() {
            // The board after the edits (or before them, if they were a dry run).
            look(&b, &load_routes(&b, &args[3])?, &o)?;
        }
        return Ok(code);
    }
    let d = load_routes(&b, &args[3])?;
    if cmd == "verify" { Ok(verify(&b, &d)) } else { look(&b, &d, &o) }
}
