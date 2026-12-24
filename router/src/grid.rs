//! The routing grid and its fixed maps.
//!
//! A track's centreline runs through cell centres, by 8-neighbour steps. The checker sees a straight
//! run as the exact box between its end centres, a 45° step as the square between its two centres
//! (which also holds the two corner centres), and a via as a disc. Every corner of these shapes is a
//! grid point, so the distance between two of them is the distance between grid points they hold.
//! Hence the maps here:
//!
//! - Between nets, it is enough to compare touched grid points (cells, and corners of 45° steps):
//!   two nets keep clear exactly when each pair of their points is `r₁ + r₂ + clearance` apart.
//!   `claim` lists, per class, the offsets that are too near.
//! - Against fixed copper, which is off the grid, each cell (as a disc) and each step (as the item the
//!   checker will see) is tested once: `allow` and `step`.

use crate::board::Board;
use swiftroute_check::{Item, DRILL, VIA};

/// Who may use a place: 0 for any net, a net's number for that net alone, or BLOCK for none. Two bytes, as the
/// maps hold six of these for every cell and class.
pub type Owner = u16;
pub const BLOCK: Owner = Owner::MAX;

pub struct Grid {
    pub nx: usize,
    pub ny: usize,
    pub nl: usize,
    pub pitch: u64,
    pub x0: u64,
    pub y0: u64,
}

impl Grid {
    pub fn new(b: &Board) -> Grid {
        let p = b.pitch;
        let nx = ((b.area.x1 - b.grid0.0) / p + 1) as usize;
        let ny = ((b.area.y1 - b.grid0.1) / p + 1) as usize;
        Grid { nx, ny, nl: b.layers.len(), pitch: p, x0: b.grid0.0, y0: b.grid0.1 }
    }

    pub fn plane(&self) -> usize {
        self.nx * self.ny
    }

    pub fn cells(&self) -> usize {
        self.nx * self.ny * self.nl
    }

    pub fn at(&self, i: usize, j: usize, l: usize) -> usize {
        (l * self.ny + j) * self.nx + i
    }

    pub fn ijl(&self, c: usize) -> (usize, usize, usize) {
        let i = c % self.nx;
        let j = (c / self.nx) % self.ny;
        let l = c / (self.nx * self.ny);
        (i, j, l)
    }

    pub fn center(&self, i: usize, j: usize) -> (u64, u64) {
        (self.x0 + i as u64 * self.pitch, self.y0 + j as u64 * self.pitch)
    }

    /// The cell whose centre is nearest to (x, y), clamped to the grid.
    pub fn nearest(&self, x: u64, y: u64) -> (usize, usize) {
        let half = self.pitch / 2;
        let i = if x <= self.x0 { 0 } else { ((x - self.x0 + half) / self.pitch) as usize };
        let j = if y <= self.y0 { 0 } else { ((y - self.y0 + half) / self.pitch) as usize };
        (min(i, self.nx - 1), min(j, self.ny - 1))
    }

    /// Cells whose centres lie within `reach` of the box [x - hw, x + hw] × [y - hh, y + hh].
    pub fn span(&self, x: u64, y: u64, hw: u64, hh: u64, reach: u64) -> (usize, usize, usize, usize) {
        let lo = |v: u64, o: u64, d: u64| -> usize { if v <= o + d { 0 } else { ((v - d - o) / self.pitch) as usize } };
        let i0 = lo(x, self.x0, hw + reach);
        let j0 = lo(y, self.y0, hh + reach);
        let i1 = min(((x + hw + reach).saturating_sub(self.x0) / self.pitch) as usize + 1, self.nx - 1);
        let j1 = min(((y + hh + reach).saturating_sub(self.y0) / self.pitch) as usize + 1, self.ny - 1);
        (min(i0, self.nx - 1), min(j0, self.ny - 1), i1, j1)
    }
}

pub fn min(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

pub fn max(a: usize, b: usize) -> usize {
    if a < b { b } else { a }
}

fn larger(a: u64, b: u64) -> u64 {
    if a < b { b } else { a }
}

fn diff(a: u64, b: u64) -> u64 {
    if a < b { b - a } else { a - b }
}

/// The router's copy of the checker's distance test, without its bounds (the router keeps values
/// small). Only the checker's answer counts in the end.
pub fn apart(e: &Item, f: &Item) -> bool {
    let dx = diff(e.x, f.x).saturating_sub(e.hw + f.hw) as u128;
    let dy = diff(e.y, f.y).saturating_sub(e.hh + f.hh) as u128;
    let need = (e.r + f.r + larger(e.clr, f.clr)) as u128;
    need * need <= dx * dx + dy * dy
}

/// Whether copper of `net` may sit by `f` if it clashes with it: never for a keepout or a hole.
fn owner_after(old: Owner, f: &Item, hole: bool) -> Owner {
    if f.net == 0 || hole || old == BLOCK {
        return BLOCK;
    }
    if old == 0 || old == f.net as Owner { f.net as Owner } else { BLOCK }
}

pub struct Maps {
    /// For each class and cell: 0 if any net may put a track's centre there, a net id if only that
    /// net may, or BLOCK.
    pub allow: Vec<Vec<Owner>>,
    /// For each class, cell and forward direction (E, S, SE, SW): the same for the step that leaves
    /// the cell that way. Index `cell * 4 + dir`.
    pub step: Vec<Vec<Owner>>,
    /// The same for a via of each class, per plane cell.
    pub via_allow: Vec<Vec<Owner>>,
    /// Victims: index `2k` is a track of class k, `2k + 1` a via of class k. For a track point of
    /// class a on layer l, `claim[a][l][v]` lists the offsets where victim v's centre would clash.
    pub claim: Vec<Vec<Vec<Vec<(i32, i32)>>>>,
    /// The same for a via of class a, on each layer.
    pub via_claim: Vec<Vec<Vec<Vec<(i32, i32)>>>>,
    /// Plane offsets where another via's drill would be too close to this class's via drill.
    pub drill_claim: Vec<Vec<(i32, i32)>>,
}


/// The cell and direction under which the step from c by (di, dj) is stored.
pub fn step_key(g: &Grid, c: usize, di: i64, dj: i64) -> Option<usize> {
    let (i, j, l) = g.ijl(c);
    let (base, dir) = match (di, dj) {
        (1, 0) => ((i as i64, j as i64), 0),
        (-1, 0) => ((i as i64 - 1, j as i64), 0),
        (0, 1) => ((i as i64, j as i64), 1),
        (0, -1) => ((i as i64, j as i64 - 1), 1),
        (1, 1) => ((i as i64, j as i64), 2),
        (-1, -1) => ((i as i64 - 1, j as i64 - 1), 2),
        (-1, 1) => ((i as i64, j as i64), 3),
        (1, -1) => ((i as i64 + 1, j as i64 - 1), 3),
        _ => return None,
    };
    if base.0 < 0 || base.1 < 0 || base.0 as usize >= g.nx || base.1 as usize >= g.ny {
        return None;
    }
    Some(g.at(base.0 as usize, base.1 as usize, l) * 4 + dir)
}

/// The item the checker sees for one step from (x, y) in direction `dir` (before merging runs,
/// which only makes items larger along their own line).
pub fn step_item(g: &Grid, x: u64, y: u64, dir: usize, layer: usize, r: u64, clr: u64) -> Item {
    let p = g.pitch;
    let half = p / 2;
    let (cx, cy, hw, hh) = match dir {
        0 => (x + half, y, half, 0),
        1 => (x, y + half, 0, half),
        2 => (x + half, y + half, half, half),
        _ => (x - half, y + half, half, half),
    };
    Item { net: 0, layers: 1 << layer, x: cx, y: cy, hw, hh, r, clr }
}

fn offsets(pitch: u64, need: u64) -> Vec<(i32, i32)> {
    let d = (need / pitch + 1) as i64;
    let mut out = Vec::new();
    let mut di = -d;
    while di <= d {
        let mut dj = -d;
        while dj <= d {
            let dx = (di.abs() as u64 * pitch) as u128;
            let dy = (dj.abs() as u64 * pitch) as u128;
            if dx * dx + dy * dy < (need as u128) * (need as u128) {
                out.push((di as i32, dj as i32));
            }
            dj += 1;
        }
        di += 1;
    }
    out
}

pub fn build(b: &Board, g: &Grid) -> Maps {
    let half = g.pitch / 2;
    let nc = b.classes.len();
    let copper = b.copper_mask();
    let mut drill_rmax = 0;
    let mut k = 0;
    while k < nc {
        drill_rmax = larger(drill_rmax, b.classes[k].via_drill / 2);
        k += 1;
    }

    let mut maps = Maps { allow: Vec::new(), step: Vec::new(), via_allow: Vec::new(), claim: Vec::new(), via_claim: Vec::new(), drill_claim: Vec::new() };
    let mut k = 0;
    while k < nc {
        let c = &b.classes[k];
        let mut allow = vec![0 as Owner; g.cells()];
        let mut step = vec![0 as Owner; g.cells() * 4];
        let mut l = 0;
        while l < g.nl {
            let r = c.width[l] / 2;
            if b.layers[l].plane {
                let mut q = 0;
                while q < g.plane() {
                    let at = l * g.plane() + q;
                    allow[at] = BLOCK;
                    let mut d = 0;
                    while d < 4 {
                        step[at * 4 + d] = BLOCK;
                        d += 1;
                    }
                    q += 1;
                }
                l += 1;
                continue;
            }
            // The area: a track's disc around the centre must lie inside it (steps between two such
            // centres then do too).
            let mut j = 0;
            while j < g.ny {
                let mut i = 0;
                while i < g.nx {
                    let (x, y) = g.center(i, j);
                    let at = g.at(i, j, l);
                    if x < b.area.x0 + r || x + r > b.area.x1 || y < b.area.y0 + r || y + r > b.area.y1 {
                        allow[at] = BLOCK;
                    }
                    let mut d = 0;
                    while d < 4 {
                        if d == 3 && x < half {
                            step[at * 4 + d] = BLOCK;
                        } else {
                            let s = step_item(g, x, y, d, l, r, 0);
                            let w = s.hw + r;
                            let h = s.hh + r;
                            if s.x < b.area.x0 + w || s.x + w > b.area.x1 || s.y < b.area.y0 + h || s.y + h > b.area.y1 {
                                step[at * 4 + d] = BLOCK;
                            }
                        }
                        d += 1;
                    }
                    i += 1;
                }
                j += 1;
            }
            for f in &b.fixed {
                if f.layers & (1 << l) == 0 {
                    continue;
                }
                let reach = g.pitch + r + f.r + larger(c.clearance, f.clr);
                let (i0, j0, i1, j1) = g.span(f.x, f.y, f.hw, f.hh, reach);
                let mut j = j0;
                while j <= j1 {
                    let mut i = i0;
                    while i <= i1 {
                        let (x, y) = g.center(i, j);
                        let at = g.at(i, j, l);
                        let point = Item { net: 0, layers: 1 << l, x, y, hw: 0, hh: 0, r, clr: c.clearance };
                        if !apart(&point, f) {
                            allow[at] = owner_after(allow[at], f, false);
                        }
                        let mut d = 0;
                        while d < 4 {
                            let ok_dir = !(d == 3 && x < half);
                            if ok_dir {
                                let s = step_item(g, x, y, d, l, r, c.clearance);
                                if !apart(&s, f) {
                                    step[at * 4 + d] = owner_after(step[at * 4 + d], f, false);
                                }
                            }
                            d += 1;
                        }
                        i += 1;
                    }
                    j += 1;
                }
            }
            l += 1;
        }
        maps.allow.push(allow);
        maps.step.push(step);

        // Vias: the copper disc on every layer, and the drill against other holes.
        let vr = c.via_d / 2;
        let vc = b.via_clearance(c.clearance, c.via_d, c.via_drill);
        let dr = c.via_drill / 2;
        let mut via = vec![0 as Owner; g.plane()];
        let mut j = 0;
        while j < g.ny {
            let mut i = 0;
            while i < g.nx {
                let (x, y) = g.center(i, j);
                if x < b.area.x0 + vr || x + vr > b.area.x1 || y < b.area.y0 + vr || y + vr > b.area.y1 {
                    via[j * g.nx + i] = BLOCK;
                }
                i += 1;
            }
            j += 1;
        }
        for f in &b.fixed {
            let hole = f.layers & DRILL != 0;
            if f.layers & (copper | VIA | DRILL) == 0 {
                continue;
            }
            let reach = larger(vr, dr) + f.r + larger(larger(vc, f.clr), b.hole_clearance);
            let (i0, j0, i1, j1) = g.span(f.x, f.y, f.hw, f.hh, reach);
            let mut j = j0;
            while j <= j1 {
                let mut i = i0;
                while i <= i1 {
                    let (x, y) = g.center(i, j);
                    let at = j * g.nx + i;
                    if f.layers & (copper | VIA) != 0 {
                        let disc = Item { net: 0, layers: copper | VIA, x, y, hw: 0, hh: 0, r: vr, clr: vc };
                        if !apart(&disc, f) {
                            via[at] = owner_after(via[at], f, false);
                        }
                    }
                    if hole {
                        let drill = Item { net: 0, layers: DRILL, x, y, hw: 0, hh: 0, r: dr, clr: b.hole_clearance };
                        if !apart(&drill, f) {
                            via[at] = BLOCK;
                        }
                    }
                    i += 1;
                }
                j += 1;
            }
        }
        maps.via_allow.push(via);

        let mut tracks = Vec::new();
        let mut vias = Vec::new();
        let mut l = 0;
        while l < g.nl {
            let mut t = Vec::new();
            let mut v = Vec::new();
            let mut m = 0;
            while m < nc {
                let o = &b.classes[m];
                let clr = larger(c.clearance, o.clearance);
                t.push(offsets(g.pitch, c.width[l] / 2 + o.width[l] / 2 + clr));
                let oc = b.via_clearance(o.clearance, o.via_d, o.via_drill);
                t.push(offsets(g.pitch, c.width[l] / 2 + o.via_d / 2 + larger(c.clearance, oc)));
                v.push(offsets(g.pitch, vr + o.width[l] / 2 + larger(vc, o.clearance)));
                v.push(offsets(g.pitch, vr + o.via_d / 2 + larger(vc, oc)));
                m += 1;
            }
            tracks.push(t);
            vias.push(v);
            l += 1;
        }
        maps.claim.push(tracks);
        maps.via_claim.push(vias);
        maps.drill_claim.push(offsets(g.pitch, dr + drill_rmax + b.hole_clearance));
        k += 1;
    }
    maps
}

/// One changed entry of the maps: which map (0 allow, 1 step, 2 via), class, index, old value.
pub type Undo = Vec<(u8, usize, usize, Owner)>;

/// Closes the maps around one more piece of fixed copper: a stub, chosen after they were built.
/// What it changes is added to `undo`.
pub fn add_fixed(maps: &mut Maps, b: &Board, g: &Grid, f: &Item, undo: &mut Undo) {
    let half = g.pitch / 2;
    let copper = b.copper_mask();
    let mut close = |what: u8, k: usize, map: &mut Vec<Owner>, at: usize| {
        let new = owner_after(map[at], f, false);
        if new != map[at] {
            undo.push((what, k, at, map[at]));
            map[at] = new;
        }
    };
    for k in 0..b.classes.len() {
        let c = &b.classes[k];
        let clr = larger(c.clearance, f.clr);
        for l in (0..g.nl).filter(|l| f.layers & (1 << l) != 0 && !b.layers[*l].plane) {
            let r = c.width[l] / 2;
            let (i0, j0, i1, j1) = g.span(f.x, f.y, f.hw, f.hh, g.pitch + r + f.r + clr);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let (x, y) = g.center(i, j);
                    let at = g.at(i, j, l);
                    let point = Item { net: 0, layers: 1 << l, x, y, hw: 0, hh: 0, r, clr: c.clearance };
                    if !apart(&point, f) {
                        close(0, k, &mut maps.allow[k], at);
                    }
                    for d in (0..4).filter(|d| !(*d == 3 && x < half)) {
                        if !apart(&step_item(g, x, y, d, l, r, c.clearance), f) {
                            close(1, k, &mut maps.step[k], at * 4 + d);
                        }
                    }
                }
            }
        }
        let vr = c.via_d / 2;
        let vc = b.via_clearance(c.clearance, c.via_d, c.via_drill);
        let (i0, j0, i1, j1) = g.span(f.x, f.y, f.hw, f.hh, vr + f.r + larger(vc, f.clr));
        for j in j0..=j1 {
            for i in i0..=i1 {
                let (x, y) = g.center(i, j);
                let disc = Item { net: 0, layers: copper | VIA, x, y, hw: 0, hh: 0, r: vr, clr: vc };
                if f.layers & copper != 0 && !apart(&disc, f) {
                    close(2, k, &mut maps.via_allow[k], j * g.nx + i);
                }
            }
        }
    }
}

/// Takes back everything `add_fixed` did after `undo` had `keep` entries.
pub fn take_back(maps: &mut Maps, undo: &mut Undo, keep: usize) {
    while undo.len() > keep {
        if let Some((what, k, at, old)) = undo.pop() {
            match what {
                0 => maps.allow[k][at] = old,
                1 => maps.step[k][at] = old,
                _ => maps.via_allow[k][at] = old,
            }
        }
    }
}
