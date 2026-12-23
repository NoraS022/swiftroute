//! What the router does about currents and noise, from the board's `elec`, `want`, `price`,
//! `height`, `near` and `hum` lines (docs/ELECTRICAL.md).
//!
//! - Noise: loud nets and soft (sensitive) nets each spread a field around their copper, and each
//!   pays for the other's. A cell of track contributes 1 / (1 + (r/H)^2)^1.5, r its distance and H
//!   the height over ground, so that a long straight track adds up to 1 / (1 + (D/H)^2), the usual
//!   estimate of crosstalk at distance D.
//! - Width: once routing is done, tracks of nets that carry current grow into the free room beside
//!   them, step by step, up to the width they want on their layer.
//! - Vias: such nets get more vias beside those they have, where there is room.
//! The checker judges the grown copper like any other.

use crate::route::{Router, ROUTED};
use crate::verify::Piece;
use swiftroute_check::{Item, COPPER};

/// How far a field reaches, in cells.
const REACH: i64 = 14;
/// Coupling 1, in the units of the fields.
const FULL: f64 = 1000.0;
/// Widths grow in steps of this many nanometres to each side.
const GROW: u64 = 25_000;

/// The field one cell of track spreads on one layer: (di, dj, strength).
pub struct Spread {
    pub layer: usize,
    pub cells: Vec<(i32, i32, u32)>,
}

fn root(v: u128) -> u64 {
    // The integer square root, by Newton's method.
    if v == 0 {
        return 0;
    }
    let mut x = 1u128 << ((128 - v.leading_zeros() as u128 + 1) / 2);
    loop {
        let y = (x + v / x) / 2;
        if y >= x {
            return x as u64;
        }
        x = y;
    }
}

/// The room between two boxes (without their radii).
fn between(a: &Item, x: u64, y: u64, hw: u64, hh: u64) -> u64 {
    let dx = a.x.abs_diff(x).saturating_sub(a.hw + hw);
    let dy = a.y.abs_diff(y).saturating_sub(a.hh + hh);
    if dx == 0 {
        dy
    } else if dy == 0 {
        dx
    } else {
        root(dx as u128 * dx as u128 + dy as u128 * dy as u128)
    }
}

impl Router {
    /// For each layer, what a track on it spreads there and on the layers near it.
    pub fn make_spreads(&mut self) {
        let pitch = self.g.pitch as f64;
        let mut l = 0;
        while l < self.g.nl {
            let mut out = Vec::new();
            let mut to = vec![(l, 0u64)];
            for &(a, b, dz) in &self.b.near {
                if a == l {
                    to.push((b, dz));
                } else if b == l {
                    to.push((a, dz));
                }
            }
            for (m, dz) in to {
                let h = self.b.height[m] as f64;
                let mut cells = Vec::new();
                let mut dj = -REACH;
                while dj <= REACH {
                    let mut di = -REACH;
                    while di <= REACH {
                        let r2 = ((di * di + dj * dj) as f64) * pitch * pitch + dz as f64 * dz as f64;
                        let q = 1.0 + r2 / (h * h);
                        let v = FULL * pitch / (2.0 * h) / (q * q.sqrt());
                        if v >= 0.5 && di * di + dj * dj <= REACH * REACH {
                            cells.push((di as i32, dj as i32, v as u32 + 1));
                        }
                        di += 1;
                    }
                    dj += 1;
                }
                out.push(Spread { layer: m, cells });
            }
            self.spreads.push(out);
            l += 1;
        }
    }

    /// The fields of pads and pours, which don't move.
    pub fn hum_fixed(&mut self) {
        let mut k = 0;
        // Where boxes overlap (a pour is many), the strongest counts, not the sum.
        let mut top: Vec<Vec<u16>> = vec![Vec::new(), Vec::new()];
        while k < self.b.hums.len() {
            let (layers, x, y, hw, hh, soft, level) = self.b.hums[k];
            k += 1;
            let which = if soft { 1 } else { 0 };
            if top[which].is_empty() {
                top[which] = vec![0; self.g.cells()];
            }
            let reach = REACH as u64 * self.g.pitch;
            let (i0, j0, i1, j1) = self.g.span(x, y, hw, hh, reach);
            let mut l = 0;
            while l < self.g.nl {
                if layers & (1u32 << l) != 0 {
                    let h = self.b.height[l] as f64;
                    let mut j = j0;
                    while j <= j1 {
                        let mut i = i0;
                        while i <= i1 {
                            let (cx, cy) = self.g.center(i, j);
                            let dx = cx.abs_diff(x).saturating_sub(hw) as f64;
                            let dy = cy.abs_diff(y).saturating_sub(hh) as f64;
                            let v = (FULL * level as f64 / 100.0 / (1.0 + (dx * dx + dy * dy) / (h * h))) as u16;
                            let at = self.g.at(i, j, l);
                            if v > top[which][at] {
                                top[which][at] = v;
                            }
                            i += 1;
                        }
                        j += 1;
                    }
                }
                l += 1;
            }
        }
        let mut c = 0;
        while c < top[0].len() {
            self.noise[c] += top[0][c] as u32;
            c += 1;
        }
        let mut c = 0;
        while c < top[1].len() {
            self.hush[c] += top[1][c] as u32;
            c += 1;
        }
    }

    /// For each net that wants width, how much dearer each cell is because fixed copper beside it
    /// leaves less than that width: the ratio of the two, in sixteenths. The price of a way then
    /// follows its resistance, not its length.
    pub fn make_squeeze(&mut self) {
        let mut n = 0;
        while n < self.nets.len() {
            let mut map = Vec::new();
            if n > 0 && !self.b.nets[n].want.is_empty() && !self.nets[n].terms.is_empty() {
                map = vec![16u8; self.g.cells()];
                let clr = self.b.class_of(n as u32).clearance;
                for f in &self.b.fixed {
                    if f.net == n as u32 || f.layers & COPPER == 0 {
                        continue;
                    }
                    let mut l = 0;
                    while l < self.g.nl {
                        let want = self.b.nets[n].want[l] / 2;
                        let base = self.b.width(n as u32, l) / 2;
                        if f.layers & (1 << l) != 0 && want > base {
                            let keep = f.r + clr.max(f.clr);
                            let (i0, j0, i1, j1) = self.g.span(f.x, f.y, f.hw, f.hh, keep + want);
                            let mut j = j0;
                            while j <= j1 {
                                let mut i = i0;
                                while i <= i1 {
                                    let (x, y) = self.g.center(i, j);
                                    let room = between(f, x, y, 0, 0).saturating_sub(keep).max(base);
                                    if room < want {
                                        let v = (want * 16 / room).min(16 * 10) as u8;
                                        let at = self.g.at(i, j, l);
                                        if v > map[at] {
                                            map[at] = v;
                                        }
                                    }
                                    i += 1;
                                }
                                j += 1;
                            }
                        }
                        l += 1;
                    }
                }
            }
            self.squeeze.push(map);
            n += 1;
        }
    }

    /// Adds (or takes away) the room a net wants beside its tracks, for `widen` to grow into. Other
    /// nets pay to run there. The field of one cell is a flat disc as wide as the wanted copper with
    /// its clearance; along a track these add up to a ridge, highest at the track.
    fn reserve(&mut self, net: usize, cells: &Vec<u32>, add: bool) {
        if self.b.nets[net].want.is_empty() || self.p.room_cost == 0 {
            return;
        }
        let clr = self.b.class_of(net as u32).clearance;
        for &c in cells {
            let (i, j, l) = self.g.ijl(c as usize);
            let need = (self.b.nets[net].want[l] / 2 + clr) / self.g.pitch;
            let r = need.min(20) as i64;
            if self.b.nets[net].want[l] <= self.b.width(net as u32, l) || r < 2 {
                continue;
            }
            let v = (200 / r) as u16;
            let mut dj = -r;
            while dj <= r {
                let mut di = -r;
                while di <= r {
                    let ii = i as i64 + di;
                    let jj = j as i64 + dj;
                    if di * di + dj * dj <= r * r && ii >= 0 && jj >= 0 && (ii as usize) < self.g.nx && (jj as usize) < self.g.ny {
                        let at = self.g.at(ii as usize, jj as usize, l);
                        if add {
                            self.room[at] += v;
                        } else {
                            self.room[at] -= v;
                        }
                    }
                    di += 1;
                }
                dj += 1;
            }
        }
    }

    /// Adds (or takes away) the field of a net's copper, given the cells it touches.
    pub fn hum(&mut self, net: usize, cells: &Vec<u32>, add: bool) {
        self.reserve(net, cells, add);
        let loud = self.b.nets[net].loud as u32;
        let soft = self.b.nets[net].soft as u32;
        if loud == 0 && soft == 0 {
            return;
        }
        for &c in cells {
            let (i, j, l) = self.g.ijl(c as usize);
            for s in &self.spreads[l] {
                for &(di, dj, v) in &s.cells {
                    let ii = i as i64 + di as i64;
                    let jj = j as i64 + dj as i64;
                    if ii < 0 || jj < 0 || ii as usize >= self.g.nx || jj as usize >= self.g.ny {
                        continue;
                    }
                    let at = self.g.at(ii as usize, jj as usize, s.layer);
                    let (a, b) = (v * loud / 100, v * soft / 100);
                    if add {
                        self.noise[at] += a;
                        self.hush[at] += b;
                    } else {
                        self.noise[at] -= a;
                        self.hush[at] -= b;
                    }
                }
            }
        }
    }

    /// What a net pays for the fields at a cell, on top of the step.
    pub fn annoyance(&self, net: usize, c: usize) -> u64 {
        let n = &self.b.nets[net];
        (self.noise[c] as u64 * n.soft + self.hush[c] as u64 * n.loud) * self.p.noise_cost / 2000
    }

    /// Half the width of step k of a net's wire w: as grown, or the class's.
    pub fn half_width(&self, net: usize, w: usize, k: usize, layer: usize) -> u64 {
        let r = self.b.width(net as u32, layer) / 2;
        let n = &self.nets[net];
        if n.wide.len() == n.wires.len() && w < n.wide.len() && n.wide[w].len() + 1 == n.wires[w].len() {
            let g = n.wide[w][k] as u64;
            if g > r {
                return g;
            }
        }
        r
    }

    /// More vias for the nets that want them: beside each via, joined to it on both its layers.
    pub fn add_vias(&mut self, order: &Vec<usize>) -> Vec<String> {
        let mut report = Vec::new();
        for &n in order {
            let want = self.b.nets[n].vias as usize;
            if want < 2 || self.nets[n].status != ROUTED || self.is_fanout(n) {
                continue;
            }
            let class = self.b.class_of(n as u32);
            let apart = class.via_drill + self.b.hole_clearance;
            let first = ((apart + self.g.pitch - 1) / self.g.pitch) as i64;
            let mut have = self.vias(n);
            let count = have.len();
            self.remove_claims(n);
            // Each via once, with the layers its wire joins there.
            let mut spots: Vec<(u32, usize, usize)> = Vec::new();
            for w in &self.nets[n].wires {
                let mut k = 0;
                while k + 1 < w.len() {
                    let (i, j, l) = self.g.ijl(w[k] as usize);
                    let (_, _, m) = self.g.ijl(w[k + 1] as usize);
                    let p = (j * self.g.nx + i) as u32;
                    if l != m && !spots.iter().any(|s| s.0 == p) {
                        spots.push((p, l, m));
                    }
                    k += 1;
                }
            }
            for (p, l, m) in spots {
                let i = p as usize % self.g.nx;
                let j = p as usize / self.g.nx;
                let mut more = 1;
                let mut dist = first;
                while more < want && dist <= 2 * first + 2 {
                    for &(di, dj) in &[(1i64, 0i64), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
                        if more >= want {
                            break;
                        }
                        if let Some(wire) = self.spur(n as u32, (i, j), (l, m), (di, dj), dist as usize) {
                            let end = self.g.ijl(wire[dist as usize] as usize);
                            let q = (end.1 * self.g.nx + end.0) as u32;
                            let clear = have.iter().all(|&o| {
                                let a = (o as usize % self.g.nx).abs_diff(end.0) as u64 * self.g.pitch;
                                let b = (o as usize / self.g.nx).abs_diff(end.1) as u64 * self.g.pitch;
                                a * a + b * b >= apart * apart
                            });
                            if clear {
                                have.push(q);
                                self.nets[n].wires.push(wire);
                                more += 1;
                            }
                        }
                    }
                    dist += 1;
                }
            }
            self.add_claims(n);
            if have.len() > count {
                report.push(format!("gave {} {} more vias, for its current", self.b.nets[n].name, have.len() - count));
            }
        }
        report
    }

    /// The wire from a via at `at` out by `dist` steps on layer l, through a new via, and back on
    /// layer m, if all of it is free.
    fn spur(&self, net: u32, at: (usize, usize), layers: (usize, usize), dir: (i64, i64), dist: usize) -> Option<Vec<u32>> {
        let mut out = Vec::new();
        let mut back = Vec::new();
        let mut k = 0;
        while k <= dist {
            let i = at.0 as i64 + dir.0 * k as i64;
            let j = at.1 as i64 + dir.1 * k as i64;
            if i < 0 || j < 0 || i as usize >= self.g.nx || j as usize >= self.g.ny {
                return None;
            }
            for &l in &[layers.0, layers.1] {
                let c = self.g.at(i as usize, j as usize, l);
                if !self.usable(net, c) || self.load(net, c) > 0 {
                    return None;
                }
                if k > 0 {
                    let from = self.g.at((i - dir.0) as usize, (j - dir.1) as usize, l);
                    if !self.step_ok(net, from, dir.0, dir.1) {
                        return None;
                    }
                    if dir.0 != 0 && dir.1 != 0 {
                        let a = self.g.at(i as usize, (j - dir.1) as usize, l);
                        let b = self.g.at((i - dir.0) as usize, j as usize, l);
                        if self.load(net, a) > 0 || self.load(net, b) > 0 {
                            return None;
                        }
                    }
                }
                if l == layers.0 {
                    out.push(c as u32);
                } else {
                    back.push(c as u32);
                }
            }
            k += 1;
        }
        let i = (at.0 as i64 + dir.0 * dist as i64) as usize;
        let j = (at.1 as i64 + dir.1 * dist as i64) as usize;
        if !self.via_ok(net, j * self.g.nx + i) || self.via_blocked(net, i, j) {
            return None;
        }
        back.reverse();
        out.append(&mut back);
        Some(out)
    }

    /// Grows the tracks of the nets that want more width into the room beside them.
    pub fn widen(&mut self, order: &Vec<usize>) -> Vec<String> {
        let mut report = Vec::new();
        let mut who = Vec::new();
        for &n in order {
            if !self.b.nets[n].want.is_empty() && self.nets[n].status == ROUTED {
                who.push((u64::MAX - self.b.nets[n].want[0], n));
            }
        }
        if who.is_empty() {
            return report;
        }
        who.sort_unstable(); // the widest first
        let mut others: Vec<Vec<Item>> = Vec::new();
        let mut n = 0;
        while n < self.nets.len() {
            let mut items = Vec::new();
            if n > 0 {
                let pieces: Vec<Piece> = self.pieces(n);
                for p in &pieces {
                    items.push(p.item);
                }
            }
            others.push(items);
            n += 1;
        }
        let mut grown = 0u64;
        let mut all = 0u64;
        for &(_, n) in &who {
            let clr = self.b.class_of(n as u32).clearance;
            let mut near: Vec<Item> = Vec::new();
            for f in &self.b.fixed {
                if f.net != n as u32 && f.layers & COPPER != 0 {
                    near.push(*f);
                }
            }
            let mut m = 1;
            while m < others.len() {
                if m != n {
                    for f in &others[m] {
                        if f.layers & COPPER != 0 {
                            near.push(*f);
                        }
                    }
                }
                m += 1;
            }
            let mut wide = Vec::new();
            let loud = self.b.nets[n].loud;
            let mut beside = vec![0u32; self.g.nl];
            for &(l, m, _) in &self.b.near {
                beside[l] |= 1 << m;
                beside[m] |= 1 << l;
            }
            for w in &self.nets[n].wires {
                let mut radii = Vec::new();
                let mut k = 0;
                while k + 1 < w.len() {
                    let (i, j, l) = self.g.ijl(w[k] as usize);
                    let (i2, j2, l2) = self.g.ijl(w[k + 1] as usize);
                    k += 1;
                    if l != l2 {
                        radii.push(0);
                        continue;
                    }
                    let base = self.b.width(n as u32, l) / 2;
                    let mut r = self.b.nets[n].want[l] / 2;
                    let (x, y) = self.g.center(i, j);
                    let (x2, y2) = self.g.center(i2, j2);
                    let e = Item {
                        net: n as u32,
                        layers: 1 << l,
                        x: (x + x2) / 2,
                        y: (y + y2) / 2,
                        hw: x.abs_diff(x2) / 2,
                        hh: y.abs_diff(y2) / 2,
                        r: 0,
                        clr,
                    };
                    let a = &self.b.area;
                    for room in [e.x - e.hw - a.x0, a.x1 - e.x - e.hw, e.y - e.hh - a.y0, a.y1 - e.y - e.hh] {
                        r = r.min(room);
                    }
                    for f in &near {
                        if r <= base {
                            break;
                        }
                        // Loud copper grows no nearer than this to soft copper, here or on a
                        // layer beside this one.
                        let shy = loud * self.b.nets[f.net as usize].soft * 200;
                        if f.layers & e.layers == 0 && (shy == 0 || f.layers & beside[l] == 0) {
                            continue;
                        }
                        let need = f.r + clr.max(f.clr) + shy.min(800_000);
                        r = r.min(between(f, e.x, e.y, e.hw, e.hh).saturating_sub(need + 2));
                    }
                    // Other nets' guarded pours keep their shape.
                    for &(layers, x, y, hw, hh) in &self.b.guards {
                        if layers & e.layers != 0 && r > base {
                            let g = between(&e, x, y, hw, hh);
                            if g > 0 {
                                r = r.min(g);
                            }
                        }
                    }
                    r = base.max(r / GROW * GROW);
                    let len = self.g.pitch * if i != i2 && j != j2 { 141 } else { 100 } / 100;
                    all += len;
                    if r > base {
                        grown += len;
                    }
                    radii.push(r as u32);
                }
                wide.push(radii);
            }
            self.nets[n].wide = wide;
            let mut items = Vec::new();
            for p in &self.pieces(n) {
                items.push(p.item);
            }
            others[n] = items;
        }
        report.push(format!("widened {} of {} mm of track on {} nets that carry current", grown / 1_000_000, all / 1_000_000, who.len()));
        report
    }
}
