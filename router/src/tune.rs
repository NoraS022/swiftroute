//! After routing: lengths, length matching by meanders, and the metrics that candidates are
//! compared by and that the SPICE export reads.

use crate::route::{Router, ROUTED};
use crate::text::mm;

/// √2 as a ratio, for 45° steps.
const ROOT2_NUM: u64 = 14142;
const ROOT2_DEN: u64 = 10000;

pub struct NetLength {
    pub total: u64,
    pub per_layer: Vec<u64>,
    pub vias: u32,
}

impl Router {
    pub fn length(&self, net: usize) -> NetLength {
        let mut out = NetLength { total: 0, per_layer: vec![0; self.g.nl], vias: 0 };
        let p = self.g.pitch;
        let total = self.nets[net].locked.len() + self.nets[net].wires.len();
        let mut w = 0;
        while w < total {
            let wire = if w < self.nets[net].locked.len() {
                &self.nets[net].locked[w]
            } else {
                &self.nets[net].wires[w - self.nets[net].locked.len()]
            };
            let mut k = 0;
            while k + 1 < wire.len() {
                let (i, j, l) = self.g.ijl(wire[k] as usize);
                let (i2, j2, l2) = self.g.ijl(wire[k + 1] as usize);
                if l != l2 {
                    out.vias += 1;
                } else {
                    let d = if i != i2 && j != j2 { p * ROOT2_NUM / ROOT2_DEN } else { p };
                    out.total += d;
                    out.per_layer[l] += d;
                }
                k += 1;
            }
            w += 1;
        }
        out
    }

    /// Lengthens `net` by about `need` nm with U-shaped bumps on its straight runs, of at most `most` cells, where they fit
    /// without coming near other nets. Returns the length added.
    pub fn meander(&mut self, net: usize, need: u64, most: usize) -> u64 {
        let p = self.g.pitch;
        let mut added = 0;
        let mut tries = 0;
        self.remove_claims(net);
        while added + p < need && tries < 64 {
            tries += 1;
            let rest = need - added;
            let height = crate::grid::min(crate::grid::max(((rest + 2 * p - 1) / (2 * p)) as usize, 1), most);
            match self.find_bump(net, height) {
                Some((w, at, cells)) => {
                    let wire = &mut self.nets[net].wires[w];
                    // Replace the one cell between `at` and `at + 2` by the bump.
                    let mut next = Vec::new();
                    let mut k = 0;
                    while k < wire.len() {
                        if k == at + 1 {
                            for &c in &cells {
                                next.push(c);
                            }
                        } else {
                            next.push(wire[k]);
                        }
                        k += 1;
                    }
                    *wire = next;
                    added += 2 * height as u64 * p;
                }
                None => break,
            }
        }
        self.add_claims(net);
        added
    }

    /// A place for a bump of `height` cells: three cells in a straight line on one layer, a, b, c,
    /// with room beside them. Returns the wire, the index of a, and the cells that replace b.
    fn find_bump(&self, net: usize, height: usize) -> Option<(usize, usize, Vec<u32>)> {
        let n = net as u32;
        let mut w = 0;
        while w < self.nets[net].wires.len() {
            let wire = &self.nets[net].wires[w];
            let mut k = 1;
            while k + 3 < wire.len() {
                let (i0, j0, l0) = self.g.ijl(wire[k] as usize);
                let (i1, j1, l1) = self.g.ijl(wire[k + 1] as usize);
                let (i2, j2, l2) = self.g.ijl(wire[k + 2] as usize);
                let along_x = j0 == j1 && j1 == j2 && l0 == l1 && l1 == l2 && i1 as i64 - i0 as i64 == i2 as i64 - i1 as i64 && i0 != i1;
                let along_y = i0 == i1 && i1 == i2 && l0 == l1 && l1 == l2 && j1 as i64 - j0 as i64 == j2 as i64 - j1 as i64 && j0 != j1;
                if along_x || along_y {
                    let mut side = -1i64;
                    while side <= 1 {
                        if let Some(cells) = self.bump_cells(n, (i0, j0), (i2, j2), l0, along_x, side, height) {
                            return Some((w, k, cells));
                        }
                        side += 2;
                    }
                }
                k += 1;
            }
            w += 1;
        }
        None
    }

    fn bump_cells(&self, n: u32, a: (usize, usize), c: (usize, usize), l: usize, along_x: bool, side: i64, height: usize) -> Option<Vec<u32>> {
        let mut cells = Vec::new();
        // Out from a, across to c's line, and back in to c (c itself stays in the wire).
        let mut path: Vec<(i64, i64)> = Vec::new();
        let (ai, aj) = (a.0 as i64, a.1 as i64);
        let (ci, cj) = (c.0 as i64, c.1 as i64);
        let mut h = 1;
        while h <= height as i64 {
            path.push(if along_x { (ai, aj + side * h) } else { (ai + side * h, aj) });
            h += 1;
        }
        let mid = if along_x { ((ai + ci) / 2, aj + side * height as i64) } else { (ai + side * height as i64, (aj + cj) / 2) };
        path.push(mid);
        let mut h = height as i64;
        while h >= 1 {
            path.push(if along_x { (ci, cj + side * h) } else { (ci + side * h, cj) });
            h -= 1;
        }
        for &(i, j) in &path {
            if i < 0 || j < 0 || i as usize >= self.g.nx || j as usize >= self.g.ny {
                return None;
            }
            let at = self.g.at(i as usize, j as usize, l);
            if self.load(n, at) != 0 {
                return None;
            }
            cells.push(at as u32);
        }
        // The whole detour, from a to c, keeps clear of fixed copper.
        let mut full = vec![self.g.at(a.0, a.1, l) as u32];
        for &c2 in &cells {
            full.push(c2);
        }
        full.push(self.g.at(c.0, c.1, l) as u32);
        if self.wire_faults(n, &full) > 0 {
            return None;
        }
        Some(cells)
    }

    /// Length matching: lengthens the short nets of each group toward its target (or its longest
    /// net). Returns a line per group for the report.
    pub fn match_lengths(&mut self) -> Vec<String> {
        let mut report = Vec::new();
        let mut gk = 0;
        while gk < self.b.groups.len() {
            let nets = self.b.groups[gk].nets.clone();
            let mut target = self.b.groups[gk].target;
            let tol = self.b.groups[gk].tolerance;
            for &n in &nets {
                if self.nets[n as usize].status == ROUTED && self.joins_all(n as usize) {
                    let len = self.length(n as usize).total;
                    if self.b.groups[gk].target == 0 && len > target {
                        target = len;
                    }
                }
            }
            for &n in &nets {
                let n = n as usize;
                if self.nets[n].status != ROUTED || !self.joins_all(n) || !self.nets[n].locked.is_empty() {
                    continue;
                }
                let len = self.length(n).total;
                if len + tol < target {
                    self.meander(n, target - len, 8);
                }
            }
            let mut lo = u64::MAX;
            let mut hi = 0;
            for &n in &nets {
                let len = self.length(n as usize).total;
                lo = if len < lo { len } else { lo };
                hi = if len > hi { len } else { hi };
            }
            let ok = hi <= target + tol && lo + tol >= target;
            report.push(format!(
                "group {} target {} min {} max {} {}",
                self.b.groups[gk].name, target, lo, hi, if ok { "ok" } else { "out-of-tolerance" }
            ));
            gk += 1;
        }
        report
    }

    /// Lengths of track that run near each other, per pair of nets and layer: what crosstalk and
    /// the SPICE coupling elements are estimated from. Each entry: (a, b, layer, length, closest gap
    /// in cells).
    pub fn couplings(&self, reach: i64) -> Vec<(u32, u32, usize, u64, u64)> {
        let g = &self.g;
        let mut owner = vec![0u32; g.cells()];
        let mut n = 1;
        while n < self.nets.len() {
            let mut k = 0;
            let total = self.nets[n].locked.len() + self.nets[n].wires.len();
            while k < total {
                let wire = if k < self.nets[n].locked.len() { &self.nets[n].locked[k] } else { &self.nets[n].wires[k - self.nets[n].locked.len()] };
                for &c in wire {
                    owner[c as usize] = n as u32;
                }
                k += 1;
            }
            n += 1;
        }
        // One record per (cell of a, nearest b): key a·2^40 + b·2^8 + layer.
        let mut hits: Vec<(u64, u64)> = Vec::new();
        let mut c = 0;
        while c < owner.len() {
            let a = owner[c];
            if a != 0 {
                let (i, j, l) = g.ijl(c);
                // For each other net nearby, the closest distance.
                let mut near: Vec<(u32, u64)> = Vec::new();
                let mut dj = -reach;
                while dj <= reach {
                    let mut di = -reach;
                    while di <= reach {
                        let ii = i as i64 + di;
                        let jj = j as i64 + dj;
                        if ii >= 0 && jj >= 0 && (ii as usize) < g.nx && (jj as usize) < g.ny {
                            let b = owner[g.at(ii as usize, jj as usize, l)];
                            if b > a {
                                let d = (if di < 0 { -di } else { di }).max(if dj < 0 { -dj } else { dj }) as u64;
                                let mut found = false;
                                let mut q = 0;
                                while q < near.len() {
                                    if near[q].0 == b {
                                        found = true;
                                        if d < near[q].1 {
                                            near[q].1 = d;
                                        }
                                    }
                                    q += 1;
                                }
                                if !found {
                                    near.push((b, d));
                                }
                            }
                        }
                        di += 1;
                    }
                    dj += 1;
                }
                for &(b, d) in &near {
                    hits.push((((a as u64) << 40) | ((b as u64) << 8) | l as u64, d));
                }
            }
            c += 1;
        }
        hits.sort_unstable();
        let mut out = Vec::new();
        let mut k = 0;
        while k < hits.len() {
            let key = hits[k].0;
            let mut count = 0u64;
            let mut gap = u64::MAX;
            while k < hits.len() && hits[k].0 == key {
                count += 1;
                if hits[k].1 < gap {
                    gap = hits[k].1;
                }
                k += 1;
            }
            let a = (key >> 40) as u32;
            let b = ((key >> 8) & 0xffff_ffff) as u32;
            let l = (key & 0xff) as usize;
            out.push((a, b, l, count * self.g.pitch, gap));
        }
        out
    }

    pub fn metrics(&self) -> String {
        let mut s = String::from("swiftroute-metrics 1\n");
        s.push_str(&format!("pitch {}\n", self.g.pitch));
        let mut l = 0;
        while l < self.g.nl {
            s.push_str(&format!("layer {} {}\n", l, self.b.layers[l].name));
            l += 1;
        }
        let mut total = 0;
        let mut vias = 0;
        let mut routed = 0;
        let mut wanted = 0;
        let mut n = 1;
        while n < self.nets.len() {
            let len = self.length(n);
            let class = self.b.class_of(n as u32);
            s.push_str(&format!("net {} {} class {} len {} vias {} width {}", n, self.b.nets[n].name, class.name, len.total, len.vias, class.width[0]));
            let mut l = 0;
            while l < self.g.nl {
                s.push_str(&format!(" L{}:{}", l, len.per_layer[l]));
                l += 1;
            }
            s.push_str(&format!(" status {}\n", crate::route::status_name(self.nets[n].status)));
            total += len.total;
            vias += len.vias;
            let st = self.nets[n].status;
            if st != crate::route::SINGLE && st != crate::route::SKIPPED {
                wanted += 1;
                if st == ROUTED && self.joins_all(n) {
                    routed += 1;
                }
            }
            let pair = self.b.nets[n].pair as usize;
            if pair != 0 && self.b.nets[n].follower {
                let lp = self.length(pair).total;
                let skew = if lp > len.total { lp - len.total } else { len.total - lp };
                s.push_str(&format!("pair {} {} skew {}\n", self.b.nets[pair].name, self.b.nets[n].name, skew));
            }
            n += 1;
        }
        for (a, b, l, len, gap) in self.couplings(3) {
            s.push_str(&format!("couple {} {} layer {} length {} gap {}\n", self.b.nets[a as usize].name, self.b.nets[b as usize].name, l, len, gap * self.g.pitch));
        }
        s.push_str(&format!("total length {} vias {} routed {} of {}\n", total, vias, routed, wanted));
        s
    }

    /// The sum over pairs where one net is noisy and the other quiet, of their parallel length.
    pub fn crosstalk(&self) -> u64 {
        let mut sum = 0;
        for (a, b, _, len, _) in self.couplings(3) {
            let ca = self.b.class_of(a);
            let cb = self.b.class_of(b);
            if (ca.noisy && cb.quiet) || (ca.quiet && cb.noisy) {
                sum += len;
            }
        }
        sum
    }

    pub fn summary_line(&self) -> String {
        let mut total = 0;
        let mut vias = 0;
        let mut n = 1;
        while n < self.nets.len() {
            let len = self.length(n);
            total += len.total;
            vias += len.vias;
            n += 1;
        }
        format!("length {} mm, {} vias", mm(total as i64), vias)
    }
}
