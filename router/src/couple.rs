//! Differential pairs, routed two at a time. The nets of a pair first go through the negotiation like any
//! others, so that a board is never left open for the sake of a pair. Then, with the board routed, each pair
//! is taken up and laid again by one search for both (`pen`), at the gap that the class asks
//! for. It may push through other nets at a price; those then settle among themselves. The new
//! pair stays only if every net is still whole and clean and the whole is worth more than before.
//!
//! The search moves a pen that draws both tracks: a state is the first net's cell, one of eight headings and
//! the side on which the partner runs. The pen starts and ends near the pads, and what it costs each net to
//! get from its pads to the pen is known exactly for each net alone (`Side::far`), as is the way still to
//! go, which makes a close lower bound. That gives the first net's whole way. The partner then takes an
//! ordinary search of its own, with the first net as a wall and the lane beside it cheap: so whatever the pen
//! glossed over (bends, vias, the ways out of the pads) comes out legal.

use crate::grid::{self, BLOCK};
use crate::route::{Router, ROUTED};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

const OUT: u32 = u32::MAX;
/// States one search may look at.
const STATES: usize = 500_000;
/// The most work for all pairs together, in cells looked at: some 20 s.
const WORK: u64 = 150_000_000;
/// The price of a right-angled corner in a pair, in hundredths of a step.
const CORNER: u64 = 150;
/// The headings of the pen, in a circle.
const HEAD: [(i64, i64); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
/// Pads of the two nets further apart than this (nm) don't belong together, nor than the way they start.
const MATES: u64 = 15_000_000;
/// Ways shorter than this (nm) aren't drawn with the pen.
const SHORT: u64 = 1_500_000;
/// How far from its pads the pen may start, in cells.
const LEAD: usize = 60;

#[derive(Default)]
struct Mix(u64);

impl Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }
    fn write_u64(&mut self, v: u64) {
        let x = (self.0 ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = x ^ (x >> 29);
    }
}

/// The part of the grid that a search looks at.
#[derive(Clone, Copy)]
struct Win {
    i0: usize,
    j0: usize,
    w: usize,
    h: usize,
}

impl Win {
    fn put(&self, i: usize, j: usize, l: usize) -> Option<usize> {
        if i < self.i0 || j < self.j0 || i >= self.i0 + self.w || j >= self.j0 + self.h {
            return None;
        }
        Some((l * self.h + j - self.j0) * self.w + i - self.i0)
    }
}

/// One net of the pair in a window. Prices are looked up when needed (`fare`, `via_fare`): stored, they
/// took more memory than the rest of the router on a large board.
struct Side {
    net: u32,
    push: Option<u64>,
    win: Win,
    /// The price of the way to the nearest target; OUT if not known.
    far: Vec<u32>,
    /// Price of a step by layer and direction, as in `Router::search`.
    step: Vec<[u32; 9]>,
}

impl Side {
    fn far(&self, i: usize, j: usize, l: usize) -> u32 {
        self.win.put(i, j, l).map_or(OUT, |at| self.far[at])
    }
}

impl Router {
    /// Lays the pairs again, side by side. `rounds` goes over them; a pair that is well laid is left alone.
    pub fn pair_up(&mut self, order: &Vec<usize>, rounds: u32, max_victims: usize) -> Vec<String> {
        let mut report = Vec::new();
        let pairs: Vec<(usize, usize)> = order.iter().filter(|n| self.b.nets[**n].pair != 0 && !self.b.nets[**n].follower).map(|n| (*n, self.b.nets[*n].pair as usize)).collect();
        if self.p.pair == 0 || pairs.is_empty() {
            return report;
        }
        let cells = self.hist.len();
        let history = std::mem::replace(&mut self.hist, vec![0; cells]);
        let before: Vec<u64> = pairs.iter().map(|p| self.together(p.0, p.1)).collect();
        let mut settled = vec![false; self.nets.len()];
        let end = self.work + WORK;
        for round in 0..rounds {
            for &(a, b) in &pairs {
                if self.work > end || self.late() {
                    settled[a] = true;
                    settled[b] = true;
                    continue;
                }
                if !self.free_net(a) || !self.free_net(b) || self.together(a, b) >= 85 {
                    settled[a] = true;
                    settled[b] = true;
                    continue;
                }
                for push in [None, Some(1000), Some(300)] {
                    if self.pair_one(a, b, push, max_victims, &settled) && self.together(a, b) >= 75 {
                        break;
                    }
                }
                if round > 0 || self.together(a, b) >= 75 {
                    settled[a] = true;
                    settled[b] = true;
                }
            }
        }
        self.hist = history;
        for (k, &(a, b)) in pairs.iter().enumerate() {
            let now = self.together(a, b);
            if now != before[k] {
                report.push(format!("pair {} / {}: {}% side by side, was {}%", self.b.nets[a].name, self.b.nets[b].name, now, before[k]));
            }
        }
        report
    }

    /// Whether a net is whole and free to be laid again.
    fn free_net(&self, n: usize) -> bool {
        self.nets[n].status == ROUTED && self.nets[n].locked.is_empty() && self.nets[n].terms.len() > 1 && self.routable(n) && !self.is_fanout(n)
            && self.joins_all(n) && !self.hints.waypoints.iter().any(|w| w.0 as usize == n)
    }

    /// The distance between the centres of the two tracks of a pair, in nm.
    fn ideal(&self, a: usize, b: usize, l: usize) -> u64 {
        let (ca, cb) = (self.b.class_of(a as u32), self.b.class_of(b as u32));
        (ca.width[l] + cb.width[l]) / 2 + ca.gap.max(cb.gap).max(ca.clearance).max(cb.clearance)
    }

    /// Steps of a net, those of them that run beside the partner, as (all, beside) in units of a hundredth.
    fn beside(&self, net: usize, mate: usize) -> (u64, u64) {
        let mut at: Vec<Vec<(i64, i64)>> = vec![Vec::new(); self.g.nl];
        for w in &self.nets[mate].wires {
            for &c in w {
                let (i, j, l) = self.g.ijl(c as usize);
                at[l].push((i as i64, j as i64));
            }
        }
        let reach: Vec<i64> = (0..self.g.nl).map(|l| self.reach2(net, mate, l)).collect();
        let (mut all, mut near) = (0, 0);
        for w in &self.nets[net].wires {
            for s in w.windows(2) {
                let (i, j, l) = self.g.ijl(s[0] as usize);
                let (i2, j2, l2) = self.g.ijl(s[1] as usize);
                if l == l2 {
                    let d = if i != i2 && j != j2 { 141 } else { 100 };
                    all += d;
                    if at[l].iter().any(|q| (q.0 - i2 as i64).pow(2) + (q.1 - j2 as i64).pow(2) <= reach[l]) {
                        near += d;
                    }
                }
            }
        }
        (all, near)
    }

    /// The square of the distance in cells up to which the tracks of a pair count as side by side.
    fn reach2(&self, a: usize, b: usize, l: usize) -> i64 {
        let d = (self.ideal(a, b, l) * 13 / 10 + self.g.pitch / 2) / self.g.pitch;
        (d * d) as i64
    }

    /// How much of a pair runs side by side, in percent.
    pub fn together(&self, a: usize, b: usize) -> u64 {
        let (x, y) = (self.beside(a, b), self.beside(b, a));
        if x.0 + y.0 == 0 { 100 } else { 100 * (x.1 + y.1) / (x.0 + y.0) }
    }

    /// What a pair costs: its nets, and more for the length it runs apart.
    fn pair_weight(&self, a: usize, b: usize) -> u64 {
        let (x, y) = (self.beside(a, b), self.beside(b, a));
        self.weight(a) + self.weight(b) + (x.0 - x.1 + y.0 - y.1) * self.p.pair / 100 + (self.corners(a) + self.corners(b)) * CORNER
    }

    /// Right-angled corners in a net's wires. A way through a gap too narrow for a slant comes out as a
    /// staircase of them, one for every cell.
    fn corners(&self, n: usize) -> u64 {
        let mut sum = 0;
        for w in &self.nets[n].wires {
            for s in w.windows(3) {
                let [(i, j, l), (i1, j1, l1), (i2, j2, l2)] = [0, 1, 2].map(|k| self.g.ijl(s[k] as usize));
                let (a, b) = ((i1 as i64 - i as i64, j1 as i64 - j as i64), (i2 as i64 - i1 as i64, j2 as i64 - j1 as i64));
                if l == l1 && l1 == l2 && a.0 * b.0 + a.1 * b.1 == 0 {
                    sum += 1;
                }
            }
        }
        sum
    }

    /// One try for one pair. `push` is the price of running through other nets, or None to let them stand.
    fn pair_one(&mut self, a: usize, b: usize, push: Option<u64>, max_victims: usize, settled: &Vec<bool>) -> bool {
        let keep = |r: &Router, n: usize| (n, r.nets[n].wires.clone(), r.nets[n].status, r.nets[n].why.clone());
        let mut saved = vec![keep(self, a), keep(self, b)];
        let mut weight = self.pair_weight(a, b);
        for n in [a, b] {
            self.remove_claims(n);
            self.nets[n].wires = Vec::new();
        }
        let pres = self.p.pres;
        self.p.pres = push.unwrap_or(pres);
        self.hard = push.is_none();
        // Whichever goes first may shut the other's pads in: try both ways round.
        let mut good = self.lay(a, b, push);
        let one = if good { self.pair_weight(a, b) } else { u64::MAX };
        let first: Vec<Vec<Vec<u32>>> = [a, b].iter().map(|n| std::mem::take(&mut self.nets[*n].wires)).collect();
        let again = self.lay(b, a, push);
        if good && (!again || self.pair_weight(a, b) >= one) {
            for (n, w) in [a, b].iter().zip(first) {
                self.nets[*n].wires = w;
            }
        } else {
            good = again;
        }
        self.hard = false;
        self.p.pres = pres;
        self.add_claims(a);
        self.add_claims(b);
        let mut set = Vec::new();
        if good {
            for m in 1..self.nets.len() {
                if m != a && m != b && !self.nets[m].claimed.is_empty() && !self.clashes(m).is_empty() {
                    if set.len() >= max_victims || settled[m] || !self.free_net(m) {
                        good = false;
                        break;
                    }
                    weight += self.weight(m);
                    saved.push(keep(self, m));
                    set.push(m);
                }
            }
        }
        if good && !set.is_empty() {
            self.near_only = true;
            good = self.negotiate_local(&set, 30, 100, None);
            self.near_only = false;
            self.hard = false;
            self.hist.iter_mut().for_each(|h| *h = 0);
        }
        good = good && self.parts(a).1.is_empty() && self.parts(b).1.is_empty();
        good = good && self.clashes(a).is_empty() && self.clashes(b).is_empty() && set.iter().all(|m| self.clashes(*m).is_empty() && self.joins_all(*m));
        good = good && self.pair_weight(a, b) + set.iter().map(|m| self.weight(*m)).sum::<u64>() < weight;
        if !good {
            for e in &saved {
                self.remove_claims(e.0);
            }
            for (m, wires, status, why) in saved {
                self.nets[m].wires = wires;
                self.nets[m].status = status;
                self.nets[m].why = why;
                self.add_claims(m);
            }
        }
        good
    }

    /// The pads that belong together, nearest first, and the order to join them in: a tree over them.
    fn mates(&self, a: usize, b: usize) -> Vec<((usize, usize), (usize, usize))> {
        let at = |t: usize| {
            let f = &self.b.fixed[self.b.terminals[t].items[0]];
            (f.x as i64, f.y as i64)
        };
        let far = |p: (i64, i64), q: (i64, i64)| (((p.0 - q.0).pow(2) + (p.1 - q.1).pow(2)) as f64).sqrt() as u64;
        let mut all = Vec::new();
        for &s in &self.nets[a].terms {
            for &t in &self.nets[b].terms {
                let d = far(at(s), at(t));
                if d <= MATES && !self.access[s].cells.is_empty() && !self.access[t].cells.is_empty() {
                    all.push((d, s, t));
                }
            }
        }
        all.sort_unstable();
        let mut nodes: Vec<(usize, usize)> = Vec::new();
        for (_, s, t) in all {
            if !nodes.iter().any(|n| n.0 == s || n.1 == t) {
                nodes.push((s, t));
            }
        }
        let mid = |n: (usize, usize)| ((at(n.0).0 + at(n.1).0) / 2, (at(n.0).1 + at(n.1).1) / 2);
        let mut tree = Vec::new();
        let mut inside = vec![false; nodes.len()];
        if !nodes.is_empty() {
            inside[0] = true;
        }
        for _ in 1..nodes.len() {
            let mut best = (u64::MAX, 0, 0);
            for (x, n) in nodes.iter().enumerate().filter(|e| inside[e.0]) {
                for (y, m) in nodes.iter().enumerate().filter(|e| !inside[e.0]) {
                    best = best.min((far(mid(*n), mid(*m)), x, y));
                }
            }
            inside[best.2] = true;
            tree.push((best.0, nodes[best.1], nodes[best.2]));
        }
        // The long ways first, while there is room. Pads close by, as in a connector that can be turned
        // over, have no way worth pairing: those join by themselves.
        tree.sort_by_key(|e| Reverse(e.0));
        tree.retain(|e| e.0 >= SHORT.max(far(at(e.1.0), at(e.1.1))).max(far(at(e.2.0), at(e.2.1))));
        tree.into_iter().map(|e| (e.1, e.2)).collect()
    }

    /// Closes the maps of class `k` around the copper of `net`, and says what to put back.
    fn wall(&mut self, net: usize, k: usize) -> grid::Undo {
        let m = self.class(net as u32);
        let mut undo = Vec::new();
        let touched = self.touched(net);
        let vias = self.vias(net);
        let (nx, ny, nl) = (self.g.nx as i64, self.g.ny as i64, self.g.nl);
        let maps = &mut self.maps;
        let g = &self.g;
        let set = |undo: &mut grid::Undo, what: u8, map: &mut Vec<grid::Owner>, at: usize| {
            if map[at] != BLOCK {
                undo.push((what, k, at, map[at]));
                map[at] = BLOCK;
            }
        };
        let mut discs: Vec<(usize, usize, bool)> = touched.iter().map(|c| { let (i, j, l) = g.ijl(*c as usize); (j * g.nx + i, l, false) }).collect();
        for &p in &vias {
            discs.extend((0..nl).map(|l| (p as usize, l, true)));
        }
        for (p, l, via) in discs {
            let (i, j) = ((p % g.nx) as i64, (p / g.nx) as i64);
            let list = if via { &maps.via_claim[m][l] } else { &maps.claim[m][l] };
            for &(di, dj) in &list[2 * k] {
                let (x, y) = (i + di as i64, j + dj as i64);
                if x < 0 || y < 0 || x >= nx || y >= ny {
                    continue;
                }
                let c = g.at(x as usize, y as usize, l);
                set(&mut undo, 0, &mut maps.allow[k], c);
                // The slanted steps that have this cell as a corner.
                for (u, v, di, dj) in [(x - 1, y, 1, 1), (x, y - 1, 1, 1), (x + 1, y, -1, 1), (x, y - 1, -1, 1)] {
                    if u >= 0 && v >= 0 && u < nx && v < ny {
                        if let Some(key) = grid::step_key(g, g.at(u as usize, v as usize, l), di, dj) {
                            set(&mut undo, 1, &mut maps.step[k], key);
                        }
                    }
                }
            }
            for &(di, dj) in &list[2 * k + 1] {
                let (x, y) = (i + di as i64, j + dj as i64);
                if x >= 0 && y >= 0 && x < nx && y < ny {
                    set(&mut undo, 2, &mut maps.via_allow[k], (y * nx + x) as usize);
                }
            }
            if via && l == 0 {
                for &(di, dj) in &maps.drill_claim[m] {
                    let (x, y) = (i + di as i64, j + dj as i64);
                    if x >= 0 && y >= 0 && x < nx && y < ny {
                        set(&mut undo, 2, &mut maps.via_allow[k], (y * nx + x) as usize);
                    }
                }
            }
        }
        undo
    }

    /// Lays both nets of a pair, whole. Neither has claims meanwhile; both may cross others in `push` mode.
    fn lay(&mut self, a: usize, b: usize, push: Option<u64>) -> bool {
        let (ka, kb) = (self.class(a as u32), self.class(b as u32));
        self.clear_own();
        self.limit = u64::MAX;
        let tree = self.mates(a, b);
        if tree.is_empty() {
            return false;
        }
        for (from, to) in tree {
            let ends = [self.access[from.0].cells.clone(), self.access[from.1].cells.clone(), self.access[to.0].cells.clone(), self.access[to.1].cells.clone()];
            let mut way = None;
            for margin in [2_000_000, 8_000_000] {
                let m = (margin / self.g.pitch) as usize;
                let mut bx = (usize::MAX, usize::MAX, 0, 0);
                for &c in ends.iter().flatten() {
                    let (i, j, _) = self.g.ijl(c as usize);
                    bx = (bx.0.min(i), bx.1.min(j), bx.2.max(i), bx.3.max(j));
                }
                let (i0, j0) = (bx.0.saturating_sub(m), bx.1.saturating_sub(m));
                let win = Win { i0, j0, w: (bx.2 + m).min(self.g.nx - 1) + 1 - i0, h: (bx.3 + m).min(self.g.ny - 1) + 1 - j0 };
                // The leads at the start are short: a part of the window will do for them.
                let (mut n0, mut n1, mut n2, mut n3) = (usize::MAX, usize::MAX, 0, 0);
                for &c in ends[0].iter().chain(&ends[1]) {
                    let (i, j, _) = self.g.ijl(c as usize);
                    (n0, n1, n2, n3) = (n0.min(i), n1.min(j), n2.max(i), n3.max(j));
                }
                let m = LEAD + (n2 - n0).max(n3 - n1);
                let (n0, n1) = (n0.saturating_sub(m).max(i0), n1.saturating_sub(m).max(j0));
                let near = Win { i0: n0, j0: n1, w: (n2 + m).min(i0 + win.w - 1) + 1 - n0, h: (n3 + m).min(j0 + win.h - 1) + 1 - n1 };
                let mut undo = self.wall(b, ka);
                let (x, xs) = (self.side(a, win, push, Some(&ends[0]), &ends[2]), self.side(a, near, push, None, &ends[0]));
                grid::take_back(&mut self.maps, &mut undo, 0);
                let mut undo = self.wall(a, kb);
                let (y, ys) = (self.side(b, win, push, Some(&ends[1]), &ends[3]), self.side(b, near, push, None, &ends[1]));
                grid::take_back(&mut self.maps, &mut undo, 0);
                if let (Some(x), Some(xs), Some(y), Some(ys)) = (x, xs, y, ys) {
                    way = self.pen(win, [&x, &xs], [&y, &ys], [from.0, from.1, to.0, to.1]).map(|w| (win, w));
                    if way.is_some() {
                        break;
                    }
                }
            }
            let Some((win, (path, lane))) = way else { return false };
            if self.wire_faults(a as u32, &path) > 0 || self.own_drill_clash(a, &path).is_some() {
                return false;
            }
            if path.len() > 1 {
                self.nets[a].wires.push(path);
            }
            // The partner: beside the pen where it can.
            let around = (win.i0, win.j0, win.i0 + win.w - 1, win.j0 + win.h - 1);
            let Some(p) = self.beside_lane(b, a, &lane, &ends[1], &ends[3], around) else { return false };
            if p.len() > 1 {
                self.nets[b].wires.push(p.clone());
            }
            // Then the first net once more, beside the way that the partner really took.
            let price = self.pair_weight(a, b);
            let lane = self.lane(a, b, &p);
            let old = self.nets[a].wires.pop();
            if let Some(q) = self.beside_lane(a, b, &lane, &ends[0], &ends[2], around) {
                if q.len() > 1 {
                    self.nets[a].wires.push(q);
                    if self.pair_weight(a, b) < price {
                        continue;
                    }
                    self.nets[a].wires.pop();
                }
            }
            self.nets[a].wires.extend(old);
        }
        // Pads without a partner, and the short hops, join by themselves.
        for (n, m, k) in [(a, b, ka), (b, a, kb)] {
            if self.nets[n].wires.is_empty() {
                return false;
            }
            let mut undo = self.wall(m, k);
            let whole = self.join_up(n);
            grid::take_back(&mut self.maps, &mut undo, 0);
            if !whole {
                return false;
            }
        }
        true
    }

    /// The cells of a net that hang together with its first pad, and those that don't yet. Wires laid by the pen
    /// need not start from the same pad, so unlike `extend_net` this takes nothing for granted.
    fn parts(&self, n: usize) -> (Vec<u32>, Vec<u32>) {
        let mut parts: Vec<&Vec<u32>> = self.nets[n].terms.iter().map(|t| &self.access[*t].cells).collect();
        parts.extend(self.nets[n].wires.iter());
        let mut inside = vec![false; parts.len()];
        inside[0] = true;
        let mut tree: std::collections::HashSet<u32, BuildHasherDefault<Mix>> = parts[0].iter().copied().collect();
        loop {
            let mut grew = false;
            for (k, p) in parts.iter().enumerate() {
                if !inside[k] && p.iter().any(|c| tree.contains(c)) {
                    inside[k] = true;
                    tree.extend(p.iter());
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let pick = |want: bool| parts.iter().zip(&inside).filter(|e| *e.1 == want).flat_map(|e| e.0.iter().copied()).collect();
        (pick(true), pick(false))
    }

    /// Joins the loose parts of a net with the cheapest ways there are. False if some part can't be reached.
    fn join_up(&mut self, n: usize) -> bool {
        let full = (0, 0, self.g.nx - 1, self.g.ny - 1);
        loop {
            let (tree, loose) = self.parts(n);
            if loose.is_empty() {
                return self.nets[n].terms.iter().all(|t| !self.access[*t].cells.is_empty());
            }
            let near = self.window(n, 12);
            let found = match self.search(n as u32, &tree, &loose, near) {
                Some(p) => Some(p),
                None => self.search(n as u32, &tree, &loose, full),
            };
            match found {
                Some(p) if p.len() > 1 => self.nets[n].wires.push(p),
                _ => return false,
            }
            // Its own vias must keep their distance from each other too.
            let c = self.b.class_of(n as u32);
            let need = (c.via_drill + self.b.hole_clearance).div_ceil(self.g.pitch) as i64;
            let vias: Vec<(i64, i64)> = self.vias(n).iter().map(|p| ((*p as usize % self.g.nx) as i64, (*p as usize / self.g.nx) as i64)).collect();
            if vias.iter().enumerate().any(|(k, u)| vias[..k].iter().any(|v| (u.0 - v.0).pow(2) + (u.1 - v.1).pow(2) < need * need)) {
                return false;
            }
        }
    }

    /// Percent of a step's price into a cell; OUT where the net can't go.
    fn fare(&self, n: u32, push: Option<u64>, c: usize) -> u32 {
        if !self.usable(n, c) {
            return OUT;
        }
        let load = self.load(n, c);
        match push {
            Some(p) => (100 + p * load).min(1_000_000) as u32,
            None if load > 0 => OUT,
            None => 100,
        }
    }

    /// The price of a via; OUT where there can be none.
    fn via_fare(&self, n: u32, push: Option<u64>, i: usize, j: usize) -> u32 {
        if !self.via_ok(n, j * self.g.nx + i) {
            return OUT;
        }
        let load: u64 = (0..self.g.nl).map(|l| self.via_load(n, self.g.at(i, j, l))).sum();
        let via = self.p.via_cost * self.hints.via_pct(n) / 100;
        match push {
            Some(p) => (via * (100 + p * load).min(1_000_000) / 100).min(1 << 28) as u32,
            None if load > 0 => OUT,
            None => via as u32,
        }
    }

    /// The distances of one net in a window to `goals`, up to `most`; None if `starts` can't reach them.
    fn side(&mut self, net: usize, win: Win, push: Option<u64>, starts: Option<&Vec<u32>>, goals: &Vec<u32>) -> Option<Side> {
        let n = net as u32;
        let (k, nl, plane) = (self.class(n), self.g.nl, win.w * win.h);
        let mut s = Side { net: n, push, win, far: vec![OUT; plane * nl], step: vec![[0; 9]; nl] };
        for l in 0..nl {
            for d in (0..9).filter(|d| *d != 4) {
                s.step[l][d] = self.step_base(n, k, l, d as i64 % 3 - 1, d as i64 / 3 - 1) as u32;
            }
        }
        // Distances back from the goals, until a start has one and some way beyond.
        let mut heap = BinaryHeap::new();
        for &c in goals {
            let (i, j, l) = self.g.ijl(c as usize);
            if let Some(at) = win.put(i, j, l).filter(|_| self.fare(n, push, c as usize) != OUT) {
                s.far[at] = 0;
                heap.push(Reverse((0u32, c)));
            }
        }
        let wait: Vec<usize> = starts.into_iter().flatten().filter_map(|c| {
            let (i, j, l) = self.g.ijl(*c as usize);
            win.put(i, j, l)
        }).collect();
        let mut end = OUT;
        while let Some(Reverse((g, c))) = heap.pop() {
            let (i, j, l) = self.g.ijl(c as usize);
            let at = win.put(i, j, l)?;
            if g > s.far[at] {
                continue;
            }
            if g > end {
                break;
            }
            self.work += 1;
            if end == OUT && wait.contains(&at) {
                end = g + g / 2 + 5000;
            }
            let here = self.fare(n, push, c as usize) as u64;
            for d in (0..9usize).filter(|d| *d != 4) {
                // Backwards: from the cell before, stepping into this one.
                let (di, dj) = (d as i64 % 3 - 1, d as i64 / 3 - 1);
                let (x, y) = (i as i64 - di, j as i64 - dj);
                if x < 0 || y < 0 {
                    continue;
                }
                let Some(to) = win.put(x as usize, y as usize, l) else { continue };
                let next = g.saturating_add((s.step[l][d] as u64 * here / 100) as u32);
                if next < s.far[to] {
                    let prev = self.g.at(x as usize, y as usize, l);
                    if self.fare(n, push, prev) != OUT && self.step_ok(n, prev, di, dj) {
                        s.far[to] = next;
                        heap.push(Reverse((next, prev as u32)));
                    }
                }
            }
            let v = self.via_fare(n, push, i, j);
            if v != OUT {
                for m in (0..nl).filter(|m| *m != l) {
                    let to = m * plane + at % plane;
                    if g.saturating_add(v) < s.far[to] && self.fare(n, push, self.g.at(i, j, m)) != OUT {
                        s.far[to] = g + v;
                        heap.push(Reverse((g + v, self.g.at(i, j, m) as u32)));
                    }
                }
            }
        }
        if end == OUT && starts.is_some() { None } else { Some(s) }
    }

    /// The way from a cell down a side's distances to its goal, both ends included.
    fn descend(&self, s: &Side, from: u32) -> Option<Vec<u32>> {
        let win = s.win;
        let mut out = vec![from];
        let mut c = from;
        loop {
            let (i, j, l) = self.g.ijl(c as usize);
            let at = win.put(i, j, l)?;
            let g = s.far[at];
            if g == 0 {
                return Some(out);
            }
            let mut next = None;
            for d in (0..9usize).filter(|d| *d != 4) {
                let (di, dj) = (d as i64 % 3 - 1, d as i64 / 3 - 1);
                let (x, y) = (i as i64 + di, j as i64 + dj);
                if x < 0 || y < 0 {
                    continue;
                }
                let Some(to) = win.put(x as usize, y as usize, l).filter(|to| s.far[*to] < g) else { continue };
                let fare = self.fare(s.net, s.push, self.g.at(x as usize, y as usize, l)) as u64;
                if s.far[to].saturating_add((s.step[l][d] as u64 * fare / 100) as u32) == g && self.step_ok(s.net, c as usize, di, dj) {
                    next = Some(self.g.at(x as usize, y as usize, l) as u32);
                    break;
                }
            }
            let via = if next.is_none() { self.via_fare(s.net, s.push, i, j) } else { OUT };
            if via != OUT {
                next = (0..self.g.nl).find(|m| *m != l && s.far(i, j, *m).saturating_add(via) == g).map(|m| self.g.at(i, j, m) as u32);
            }
            c = next?;
            out.push(c);
        }
    }

    /// The pen. `x` and `y` are each net's distances to its goal and to its start, `pads` the terminals
    /// (start of a, of b, goal of a, of b). Returns the first net's way and the lane beside its drawn part.
    fn pen(&mut self, win: Win, x: [&Side; 2], y: [&Side; 2], pads: [usize; 4]) -> Option<(Vec<u32>, Vec<u32>)> {
        let (a, b, nl, plane) = (x[0].net as usize, y[0].net as usize, self.g.nl, win.w * win.h);
        let pitch = self.g.pitch;
        let (ca, cb) = (self.b.class_of(a as u32).clone(), self.b.class_of(b as u32).clone());
        let clr = ca.clearance.max(cb.clearance);
        // Offsets to the partner, in cells: straight and slanted. A slanted step fills a square (see
        // `grid`), so slanted tracks need one cell more than the distance says.
        let gaps: Vec<[i64; 2]> = (0..nl).map(|l| {
            let (ideal, need) = (self.ideal(a, b, l) as f64 / pitch as f64, ((ca.width[l] + cb.width[l]) / 2 + clr) as f64 / pitch as f64);
            let r2 = std::f64::consts::SQRT_2;
            [(ideal.round() as i64).max(need.ceil() as i64), ((ideal / r2).round() as i64).max((need / r2).ceil() as i64 + 1)]
        }).collect();
        let (va, vb) = (self.b.via_clearance(ca.clearance, ca.via_d, ca.via_drill), self.b.via_clearance(cb.clearance, cb.via_d, cb.via_drill));
        let vias = ((ca.via_d + cb.via_d) / 2 + va.max(vb)).max((ca.via_drill + cb.via_drill) / 2 + self.b.hole_clearance).div_ceil(pitch) as i64;
        let apart = 100 + self.p.pair;
        let pad = pads.map(|t| {
            let f = &self.b.fixed[self.b.terminals[t].items[0]];
            let (i, j) = self.g.nearest(f.x, f.y);
            (i as i64, j as i64)
        });
        // Leads that cross need vias.
        let cross = |p0: (i64, i64), p1: (i64, i64), q0: (i64, i64), q1: (i64, i64)| {
            let turn = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).signum();
            turn(p0, p1, q0) * turn(p0, p1, q1) < 0 && turn(q0, q1, p0) * turn(q0, q1, p1) < 0
        };
        let detour = 2 * self.p.via_cost;
        let reach = (LEAD as u32 * 100).max(((pad[0].0 - pad[1].0).abs() + (pad[0].1 - pad[1].1).abs()) as u32 * 120);
        // The partner's cell for a cell of the first net, a heading and a side (0 or 1).
        let mate = |i: usize, j: usize, l: usize, h: usize, side: usize| -> Option<(usize, usize)> {
            let k = gaps[l][h % 2] * if side == 0 { 1 } else { -1 };
            let (u, v) = (i as i64 - HEAD[h].1 * k, j as i64 + HEAD[h].0 * k);
            if u < 0 || v < 0 { None } else { win.put(u as usize, v as usize, l).map(|_| (u as usize, v as usize)) }
        };
        let place = |i: usize, j: usize, l: usize| (l * win.h + j - win.j0) * win.w + i - win.i0;
        let mut best: HashMap<u64, (u32, u64), BuildHasherDefault<Mix>> = HashMap::default(); // price and where from
        let mut heap = BinaryHeap::new();
        const START: u64 = u64::MAX;
        // Where pads lie far apart there are very many places to start: every second or third will do.
        let first = x[1].win;
        let near = x[1].far.iter().filter(|f| **f <= reach).count();
        let skip = (1..).find(|k| near / (k * k) <= 12_000).unwrap_or(1);
        for l in 0..nl {
            for j in first.j0..first.j0 + first.h {
                for i in first.i0..first.i0 + first.w {
                    let at = place(i, j, l);
                    let (f, g) = (x[1].far(i, j, l), x[0].far[at]);
                    if f == OUT || g == OUT || i % skip != 0 || j % skip != 0 || f > reach.min(g + 1000) {
                        continue; // far from the start already: the pen would have started earlier
                    }
                    for h in 0..8 {
                        for side in 0..2 {
                            let Some((u, v)) = mate(i, j, l, h, side) else { continue };
                            let to = place(u, v, l);
                            let lead = y[1].far(u, v, l);
                            if lead == OUT || y[0].far[to] == OUT {
                                continue;
                            }
                            let mut price = (f as u64 + lead as u64) * apart / 100;
                            if cross(pad[0], (i as i64, j as i64), pad[1], (u as i64, v as i64)) {
                                price += detour;
                            }
                            let key = (at * 16 + h * 2 + side) as u64;
                            best.insert(key, (price as u32, START));
                            heap.push(Reverse((price as u32 + g + y[0].far[to], key)));
                        }
                    }
                }
            }
        }
        let mut last = (OUT, START);
        let mut looked = 0;
        let mut taken: std::collections::HashSet<u64, BuildHasherDefault<Mix>> = Default::default();
        while let Some(Reverse((f, key))) = heap.pop() {
            if f >= last.0 || looked > STATES {
                break;
            }
            if !taken.insert(key) {
                continue;
            }
            looked += 1;
            let g = best[&key].0;
            let (at, h, side) = (key as usize / 16, key as usize / 2 % 8, key as usize % 2);
            let (l, j, i) = (at / plane, at % plane / win.w + win.j0, at % win.w + win.i0);
            let (u, v) = mate(i, j, l, h, side)?;
            let to = place(u, v, l);
            // The pen may stop here.
            let mut stop = g as u64 + (x[0].far[at] as u64 + y[0].far[to] as u64) * apart / 100;
            if cross((i as i64, j as i64), pad[2], (u as i64, v as i64), pad[3]) {
                stop += detour;
            }
            if stop < last.0 as u64 {
                last = (stop as u32, key);
            }
            let mut go = |i: usize, j: usize, l: usize, h: usize, price: u64| {
                let Some((u, v)) = mate(i, j, l, h, side) else { return };
                let (p, q) = (place(i, j, l), place(u, v, l));
                if x[0].far[p] == OUT || y[0].far[q] == OUT {
                    return;
                }
                let next = (g as u64 + price).min(OUT as u64 / 4) as u32;
                let key2 = (p * 16 + h * 2 + side) as u64;
                if best.get(&key2).is_none_or(|b| next < b.0) {
                    best.insert(key2, (next, key));
                    heap.push(Reverse((next.saturating_add(x[0].far[p]).saturating_add(y[0].far[q]), key2)));
                }
            };
            for turn in [0, 1, 7] {
                let h2 = (h + turn) % 8;
                let (di, dj) = HEAD[h2];
                let d = ((dj + 1) * 3 + di + 1) as usize;
                let Some((u, v)) = mate(i, j, l, h2, side) else { continue };
                let (i2, j2, u2, v2) = (i as i64 + di, j as i64 + dj, u as i64 + di, v as i64 + dj);
                if i2 < 0 || j2 < 0 || u2 < 0 || v2 < 0 {
                    continue;
                }
                let (Some(p), Some(q)) = (win.put(i2 as usize, j2 as usize, l), win.put(u2 as usize, v2 as usize, l)) else { continue };
                if x[0].far[p] == OUT || y[0].far[q] == OUT || !self.step_ok(a as u32, self.g.at(i, j, l), di, dj) || !self.step_ok(b as u32, self.g.at(u, v, l), di, dj) {
                    continue;
                }
                let fares = [self.fare(a as u32, x[0].push, self.g.at(i2 as usize, j2 as usize, l)) as u64, self.fare(b as u32, y[0].push, self.g.at(u2 as usize, v2 as usize, l)) as u64];
                let price = (x[0].step[l][d] as u64 * fares[0] + y[0].step[l][d] as u64 * fares[1]) / 100;
                go(i2 as usize, j2 as usize, l, h2, price + if turn == 0 { 0 } else { 20 });
            }
            // Two vias: the partner's a little further out if the tracks run closer than vias may.
            let up = self.via_fare(a as u32, x[0].push, i, j);
            if up != OUT {
                let k = if side == 0 { 1 } else { -1 };
                let (ox, oy) = (-HEAD[h].1 * k, HEAD[h].0 * k);
                let out = (0..=vias).find(|n| {
                    let (dx, dy) = (u as i64 + ox * n - i as i64, v as i64 + oy * n - j as i64);
                    dx * dx + dy * dy >= vias * vias
                });
                let spot = out.and_then(|n| {
                    let (s, t) = (u as i64 + ox * n, v as i64 + oy * n);
                    if s < 0 || t < 0 { None } else { win.put(s as usize, t as usize, 0).map(|_| (n, self.via_fare(b as u32, y[0].push, s as usize, t as usize))) }
                });
                if let Some((n, v)) = spot.filter(|s| s.1 != OUT) {
                    for m in (0..nl).filter(|m| *m != l) {
                        go(i, j, m, h, up as u64 + v as u64 + n as u64 * 2 * 100);
                    }
                }
            }
        }
        self.work += looked as u64 * 4;
        if last.1 == START {
            return None;
        }
        let cell = |key: u64| {
            let at = key as usize / 16;
            self.g.at(at % win.w + win.i0, at % plane / win.w + win.j0, at / plane) as u32
        };
        let mut drawn = Vec::new();
        let mut k = last.1;
        while k != START {
            if drawn.last() != Some(&cell(k)) {
                drawn.push(cell(k));
            }
            k = best[&k].1;
        }
        drawn.reverse();
        let mut path = self.descend(x[1], drawn[0])?;
        path.reverse();
        path.extend(drawn.iter().skip(1));
        let end = self.descend(x[0], drawn[drawn.len() - 1])?;
        path.extend(end.iter().skip(1));
        // The leads may run over the drawn part: cut the loops out.
        let mut clean: Vec<u32> = Vec::new();
        for c in path {
            if let Some(k) = clean.iter().position(|d| *d == c) {
                clean.truncate(k);
            }
            clean.push(c);
        }
        let lane = self.lane(a, b, &drawn);
        Some((clean, lane))
    }

    /// The cells at the pair's distance from a way.
    fn lane(&self, a: usize, b: usize, way: &Vec<u32>) -> Vec<u32> {
        let mut lane = Vec::new();
        for &c in way {
            let (i, j, l) = self.g.ijl(c as usize);
            let ideal = self.ideal(a, b, l) as f64 / self.g.pitch as f64;
            let r = ideal.ceil() as i64 + 1;
            for dj in -r..=r {
                for di in -r..=r {
                    let d = ((di * di + dj * dj) as f64).sqrt();
                    let (u, v) = (i as i64 + di, j as i64 + dj);
                    if (d - ideal).abs() < 1.1 && u >= 0 && v >= 0 && (u as usize) < self.g.nx && (v as usize) < self.g.ny {
                        lane.push(self.g.at(u as usize, v as usize, l) as u32);
                    }
                }
            }
        }
        lane
    }

    /// The cheapest way for `net` with `mate` as a wall, where every step outside `lane` costs more.
    fn beside_lane(&mut self, net: usize, mate: usize, lane: &Vec<u32>, from: &Vec<u32>, to: &Vec<u32>, around: (usize, usize, usize, usize)) -> Option<Vec<u32>> {
        for &c in lane {
            self.couple[c as usize] = 1;
        }
        self.off_lane = 100 + self.p.pair;
        let k = self.class(net as u32);
        let mut undo = self.wall(mate, k);
        let found = self.search(net as u32, from, to, around);
        grid::take_back(&mut self.maps, &mut undo, 0);
        self.off_lane = 0;
        for &c in lane {
            self.couple[c as usize] = 0;
        }
        found.filter(|p| self.own_drill_clash(net, p).is_none())
    }

    /// Evens out the lengths of each whole pair with small bumps in the shorter net.
    pub fn match_pairs(&mut self) -> Vec<String> {
        let mut report = Vec::new();
        for a in 1..self.nets.len() {
            let b = self.b.nets[a].pair as usize;
            if self.p.pair == 0 || b == 0 || self.b.nets[a].follower || !self.free_net(a) || !self.free_net(b) {
                continue;
            }
            let (x, y) = (self.length(a).total, self.length(b).total);
            let (short, need) = if x < y { (a, y - x) } else { (b, x - y) };
            if need <= self.g.pitch {
                continue;
            }
            let added = self.meander(short, need, 3);
            if added > 0 {
                report.push(format!("pair {} / {}: lengths differ by {} mm, was {} mm", self.b.nets[a].name, self.b.nets[b].name,
                    crate::text::mm((need as i64 - added as i64).abs()), crate::text::mm(need as i64)));
            }
        }
        report
    }
}
