//! Ways out for pads that the grid serves badly. The pins of a fine-pitch chip leave a track one line
//! to come in on, and that line is often on no grid point, least of all if the chip is turned. Such a pad gets
//! a stub: a short track off the grid, found by a small search on points STEP apart around the pad's own
//! centre, that ends on a grid cell from which its net can go on. A stub may be narrower than the net's
//! tracks, down to the board's narrowest. Stubs are chosen before routing, and are walls to other nets.

use crate::grid::{self, apart, BLOCK};
use crate::route::Router;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use swiftroute_check::Item;

/// The distance between points of the search, in nm. It is also the longest box that slanted copper is
/// checked as: such a box reaches at most 0.7 of its length beyond the copper.
pub const STEP: u64 = 20_000;
/// How far from its pad a stub may end, beyond the pad's own length.
const REACH: u64 = 1_200_000;
/// A cell is a way out if the net can reach this much area from it, in nm², or a place for a via.
const ROOM: u64 = 6_000_000_000_000;
/// How many orders to try.
const ROUNDS: usize = 12;

#[derive(Clone)]
pub struct Stub {
    pub layer: usize,
    pub cell: u32,
    /// Corners from the pad's centre to the cell's.
    pub path: Vec<(u64, u64)>,
    pub width: u64,
}

impl Stub {
    /// The checker's items: one for each straight piece, small boxes along slanted ones.
    pub fn items(&self, net: u32, clr: u64) -> Vec<Item> {
        let mut out = Vec::new();
        for w in self.path.windows(2) {
            boxes(w[0], w[1], |x, y, hw, hh| {
                out.push(Item { net, layers: 1 << self.layer, x, y, hw, hh, r: self.width / 2, clr });
                true
            });
        }
        out
    }
}

/// Calls `f` with boxes that cover the line from a to b, until it says no. Whether it never did.
fn boxes(a: (u64, u64), b: (u64, u64), mut f: impl FnMut(u64, u64, u64, u64) -> bool) -> bool {
    let (dx, dy) = (a.0.abs_diff(b.0), a.1.abs_diff(b.1));
    let n = if dx == 0 || dy == 0 { 1 } else { dx.max(dy).div_ceil(STEP) };
    let at = |p: u64, q: u64, k: u64| if q >= p { p + (q - p) * k / n } else { p - (p - q) * k / n };
    (0..n).all(|k| {
        let (xa, xb, ya, yb) = (at(a.0, b.0, k), at(a.0, b.0, k + 1), at(a.1, b.1, k), at(a.1, b.1, k + 1));
        let (sx, sy) = (xa.abs_diff(xb), ya.abs_diff(yb));
        f(xa.min(xb) + sx / 2, ya.min(yb) + sy / 2, sx.div_ceil(2), sy.div_ceil(2))
    })
}

/// Everything one search needs to know.
struct Around {
    net: u32,
    layer: usize,
    clr: u64,
    /// Copper of other nets near the pad.
    walls: Vec<Item>,
}

impl Around {
    fn free(&self, x: u64, y: u64, hw: u64, hh: u64, r: u64) -> bool {
        let e = Item { net: self.net, layers: 1 << self.layer, x, y, hw, hh, r, clr: self.clr };
        self.walls.iter().all(|f| apart(&e, f))
    }

    fn line(&self, a: (u64, u64), b: (u64, u64), r: u64) -> bool {
        boxes(a, b, |x, y, hw, hh| self.free(x, y, hw, hh, r))
    }
}

impl Router {
    /// Gives stubs to the pads that have no cell of their own, or none that leads anywhere.
    pub fn find_stubs(&mut self) {
        // A net of one pad, or one that a pour joins, needs no way out.
        let live: Vec<usize> = (0..self.b.terminals.len()).filter(|t| {
            let net = self.b.terminals[*t].net as usize;
            self.nets[net].terms.len() >= 2 && !(self.b.nets[net].pour && self.on_zone(*t))
        }).collect();
        let mut need: Vec<usize> = Vec::new();
        let mut seen = HashMap::new();
        for &t in &live {
            if !self.access[t].cells.iter().any(|c| self.leads_out(self.b.terminals[t].net, *c, &mut seen)) {
                need.push(t);
            }
        }
        if need.is_empty() {
            return;
        }
        // Each stub is a wall to the pins after it, and may shut in one before it. Those that end up
        // without a way out go first in another round; the best round counts.
        let own: Vec<Vec<u32>> = self.access.iter().map(|a| a.cells.clone()).collect();
        let mut best: Option<(usize, Vec<(usize, Stub)>)> = None;
        let mut undo = Vec::new();
        for _ in 0..ROUNDS {
            let mut stubs: Vec<(usize, Stub)> = Vec::new();
            let mut walls: Vec<Item> = Vec::new();
            let mut stuck: Vec<usize> = Vec::new();
            // Pads that have a way out so far, and where it starts.
            let mut out: Vec<(usize, Vec<u32>)> = live.iter().filter(|t| !need.contains(t)).map(|t| (*t, own[*t].clone())).collect();
            for &t in &need {
                match self.stub_for(t, &walls, &out) {
                    Some(s) => {
                        let net = self.b.terminals[t].net;
                        for f in s.items(net, self.b.class_of(net).clearance) {
                            grid::add_fixed(&mut self.maps, &self.b, &self.g, &f, &mut undo);
                            walls.push(f);
                        }
                        out.push((t, vec![s.cell]));
                        stubs.push((t, s));
                    }
                    None => stuck.push(t),
                }
            }
            let mut seen = HashMap::new();
            let ends: HashMap<usize, u32> = stubs.iter().map(|x| (x.0, x.1.cell)).collect();
            for &t in &live {
                let net = self.b.terminals[t].net;
                let out = match ends.get(&t) {
                    Some(c) => self.leads_out(net, *c, &mut seen),
                    None => own[t].iter().any(|c| self.leads_out(net, *c, &mut seen)),
                };
                if !out && !stuck.contains(&t) {
                    stuck.push(t);
                }
            }
            grid::take_back(&mut self.maps, &mut undo, 0);
            if best.as_ref().is_none_or(|b| stuck.len() < b.0) {
                best = Some((stuck.len(), stubs));
            }
            if stuck.is_empty() {
                break;
            }
            let mut next = stuck.clone();
            next.extend(need.iter().filter(|t| !stuck.contains(t)));
            if next == need {
                break;
            }
            need = next;
        }
        for (t, s) in best.map(|b| b.1).unwrap_or_default() {
            let net = self.b.terminals[t].net;
            for f in s.items(net, self.b.class_of(net).clearance) {
                grid::add_fixed(&mut self.maps, &self.b, &self.g, &f, &mut undo);
            }
            self.access[t].cells = vec![s.cell];
            self.access[t].stub = Some(s);
        }
    }

    fn on_zone(&self, t: usize) -> bool {
        let term = &self.b.terminals[t];
        term.items.iter().any(|i| self.b.fixed[*i].layers & self.b.nets[term.net as usize].zones != 0)
    }

    /// Whether `net` can leave from cell c: to a place for a via, or far enough along the layer.
    fn leads_out(&self, net: u32, c: u32, seen: &mut HashMap<(u32, u32), bool>) -> bool {
        if let Some(v) = seen.get(&(net, c)) {
            return *v;
        }
        let mut found = vec![c];
        let mut known: HashSet<u32> = HashSet::from([c]);
        let enough = (ROOM / (self.g.pitch * self.g.pitch)) as usize;
        let mut k = 0;
        let mut ok = false;
        while k < found.len() && !ok {
            let at = found[k] as usize;
            k += 1;
            let (i, j, l) = self.g.ijl(at);
            ok = self.g.nl > 1 && self.via_ok(net, j * self.g.nx + i) || found.len() >= enough;
            for (di, dj) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
                let (i2, j2) = (i as i64 + di, j as i64 + dj);
                if i2 < 0 || j2 < 0 || i2 as usize >= self.g.nx || j2 as usize >= self.g.ny {
                    continue;
                }
                let d = self.g.at(i2 as usize, j2 as usize, l);
                if self.usable(net, d) && self.step_ok(net, at, di, dj) && known.insert(d as u32) {
                    found.push(d as u32);
                }
            }
        }
        seen.insert((net, c), ok);
        ok
    }

    fn stub_for(&mut self, t: usize, chosen: &[Item], out: &[(usize, Vec<u32>)]) -> Option<Stub> {
        let net = self.b.terminals[t].net;
        let pad = self.b.fixed[self.b.terminals[t].items[0]];
        let own: Vec<Item> = self.b.terminals[t].items.iter().map(|i| self.b.fixed[*i]).collect();
        let mut best: Option<(u64, Stub)> = None;
        let close = |t: usize, b: &crate::board::Board| {
            let f = &b.fixed[b.terminals[t].items[0]];
            f.x.abs_diff(pad.x).max(f.y.abs_diff(pad.y)) <= f.hw.max(f.hh) + pad.hw.max(pad.hh) + 2 * REACH
        };
        let watch: Vec<(u32, Vec<u32>)> = out.iter().filter(|x| close(x.0, &self.b)).map(|x| (self.b.terminals[x.0].net, x.1.clone())).collect();
        let layers: Vec<usize> = (0..self.g.nl).filter(|l| pad.layers & 1 << l != 0 && !self.b.layers[*l].plane).collect();
        for l in layers {
            let full = self.b.width(net, l);
            let least = self.b.classes.iter().map(|c| c.width[l]).min().unwrap_or(full);
            let floor = if self.b.neck > 0 { self.b.neck.min(full) } else { least };
            // A pad drawn as one piece, narrower than the track: no wider than the pad, as people do it.
            let side = 2 * (pad.hw.min(pad.hh) + pad.r);
            let first = if own.len() == 1 { side.clamp(floor.max(least.min(full)).min(full), full) } else { full };
            let mut widths = vec![first, (first + floor) / 2, floor];
            widths.iter_mut().for_each(|w| *w -= *w % 2);
            widths.dedup();
            for w in widths {
                if let Some((cost, s)) = self.dig(net, l, &pad, &own, w, chosen, &watch) {
                    if best.as_ref().is_none_or(|b| cost < b.0) {
                        best = Some((cost, s));
                    }
                    break;
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Whether these pads all keep a way out once the stub is there, and the stub has one itself.
    fn all_lead_out(&mut self, net: u32, s: &Stub, watch: &[(u32, Vec<u32>)]) -> bool {
        let mut undo = Vec::new();
        for f in s.items(net, self.b.class_of(net).clearance) {
            grid::add_fixed(&mut self.maps, &self.b, &self.g, &f, &mut undo);
        }
        let mut seen = HashMap::new();
        let ok = self.leads_out(net, s.cell, &mut seen) && watch.iter().all(|(n, cells)| cells.iter().any(|c| self.leads_out(*n, *c, &mut seen)));
        grid::take_back(&mut self.maps, &mut undo, 0);
        ok
    }

    /// The shortest stub of width `w` from the pad's centre to a cell that leads out, and that shuts
    /// in none of the pads in `watch`.
    #[allow(clippy::too_many_arguments)]
    fn dig(&mut self, net: u32, l: usize, pad: &Item, own: &[Item], w: u64, chosen: &[Item], watch: &[(u32, Vec<u32>)]) -> Option<(u64, Stub)> {
        let clr = self.b.class_of(net).clearance;
        let long = own.iter().map(|f| f.x.abs_diff(pad.x) + f.hw + f.r).max()?.max(own.iter().map(|f| f.y.abs_diff(pad.y) + f.hh + f.r).max()?);
        let reach = long.min(3_000_000) + REACH;
        let near = |f: &&Item| {
            f.layers & 1 << l != 0 && f.net != net && f.x.abs_diff(pad.x) <= f.hw + f.r + reach + w + clr.max(f.clr) + self.g.pitch * 2 && f.y.abs_diff(pad.y) <= f.hh + f.r + reach + w + clr.max(f.clr) + self.g.pitch * 2
        };
        let around = Around { net, layer: l, clr, walls: self.b.fixed.iter().chain(chosen).filter(near).copied().collect() };
        let n = (reach / STEP) as i64;
        let side = (2 * n + 1) as usize;
        let key = |a: i64, b: i64| (b + n) as usize * side + (a + n) as usize;
        let place = |a: i64, b: i64| -> Option<(u64, u64)> { Some((pad.x.checked_add_signed(a * STEP as i64)?, pad.y.checked_add_signed(b * STEP as i64)?)) };
        let area = self.b.area;
        let r = w / 2;
        let inside = |p: (u64, u64)| p.0 >= area.x0 + r && p.0 + r <= area.x1 && p.1 >= area.y0 + r && p.1 + r <= area.y1;
        if !around.free(pad.x, pad.y, 0, 0, r) {
            return None;
        }
        let mut cost = vec![u64::MAX; side * side];
        let mut from = vec![0usize; side * side];
        let mut heap = BinaryHeap::new();
        // Length so far, place, and how it was reached: a turn costs a little. ENDS + cell is a stub's end.
        const ENDS: usize = 16;
        cost[key(0, 0)] = 0;
        heap.push(Reverse((0u64, 0i64, 0i64, 8usize)));
        const DIRS: [(i64, i64, u64); 8] = [(1, 0, 100), (1, 1, 141), (0, 1, 100), (-1, 1, 141), (-1, 0, 100), (-1, -1, 141), (0, -1, 100), (1, -1, 141)];
        let full = self.b.width(net, l) / 2;
        // The cheapest end offered so far for each cell; dear ends that come after many refusals don't pay.
        let mut offered: HashMap<usize, u64> = HashMap::new();
        let mut refused: HashSet<usize> = HashSet::new();
        while let Some(Reverse((c, a, b, dir))) = heap.pop() {
            if dir >= ENDS {
                let cell = dir - ENDS;
                if refused.contains(&cell) {
                    continue;
                }
                let s = self.stub_along(l, w, cell as u32, |k| (k != key(0, 0)).then(|| from[k]), key(a, b), |k| place((k % side) as i64 - n, (k / side) as i64 - n));
                if let Some(s) = s {
                    if self.all_lead_out(net, &s, watch) {
                        return Some((c + if w < self.b.width(net, l) { 200 } else { 0 }, s));
                    }
                }
                refused.insert(cell);
                if refused.len() >= 60 {
                    return None;
                }
                continue;
            }
            if c > cost[key(a, b)] {
                continue;
            }
            let p = place(a, b)?;
            // A straight hop to a grid cell close by ends the stub.
            let (ci, cj) = self.g.nearest(p.0, p.1);
            for (i, j) in [(ci, cj), (ci + 1, cj), (ci.wrapping_sub(1), cj), (ci, cj + 1), (ci, cj.wrapping_sub(1))] {
                if i >= self.g.nx || j >= self.g.ny {
                    continue;
                }
                let q = self.g.center(i, j);
                let hop = p.0.abs_diff(q.0) + p.1.abs_diff(q.1);
                let total = c + 100 * hop / STEP + if hop > 0 { 60 } else { 0 };
                let at = self.g.at(i, j, l);
                if hop > 2 * self.g.pitch || refused.contains(&at) || offered.get(&at).is_some_and(|o| total >= *o) {
                    continue;
                }
                // The net's tracks go on from here at their full width.
                if self.usable(net, at) && self.maps.allow[self.class(net)][at] != BLOCK && around.free(q.0, q.1, 0, 0, full) && around.line(p, q, r) {
                    offered.insert(at, total);
                    heap.push(Reverse((total, a, b, ENDS + at)));
                }
            }
            for (d, (da, db, len)) in DIRS.iter().enumerate() {
                let (a2, b2) = (a + da, b + db);
                if a2.abs() > n || b2.abs() > n {
                    continue;
                }
                let bend = if dir == 8 || dir == d { 0 } else { 40 };
                let c2 = c + len + bend;
                if c2 >= cost[key(a2, b2)] {
                    continue;
                }
                if let Some(q) = place(a2, b2) {
                    if inside(q) && around.line(p, q, r) {
                        cost[key(a2, b2)] = c2;
                        from[key(a2, b2)] = key(a, b);
                        heap.push(Reverse((c2, a2, b2, d)));
                    }
                }
            }
        }
        None
    }

    /// The stub that ends on `cell`, from the search's last point back to the pad, corners only.
    fn stub_along(&self, layer: usize, width: u64, cell: u32, before: impl Fn(usize) -> Option<usize>, last: usize, place: impl Fn(usize) -> Option<(u64, u64)>) -> Option<Stub> {
        let (i, j, _) = self.g.ijl(cell as usize);
        let mut all = vec![self.g.center(i, j)];
        let mut at = Some(last);
        while let Some(k) = at {
            all.push(place(k)?);
            at = before(k);
        }
        all.reverse();
        all.dedup();
        let mut path: Vec<(u64, u64)> = Vec::new();
        for p in all {
            if path.len() >= 2 {
                let (o, q) = (path[path.len() - 2], path[path.len() - 1]);
                let d = |u: (u64, u64), v: (u64, u64)| (v.0 as i128 - u.0 as i128, v.1 as i128 - u.1 as i128);
                let (e, f) = (d(o, q), d(q, p));
                if e.0 * f.1 == e.1 * f.0 && e.0 * f.0 + e.1 * f.1 > 0 {
                    path.pop();
                }
            }
            path.push(p);
        }
        Some(Stub { layer, cell, path, width })
    }
}
