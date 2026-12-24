//! From routes to the checker's items, and the verdict. The functions called from `swiftroute_check` are
//! the checker; everything else here only prepares their input or explains a refusal.

use crate::route::{Router, ROUTED};
use swiftroute_check::{Item, Link, COPPER, DRILL, VIA};

/// One routed item, and the net and wire it came from (for messages and rip-up).
pub struct Piece {
    pub item: Item,
    pub net: u32,
}

pub struct Verdict {
    /// The checker's answer on clearance: `swiftroute_check::clean`.
    pub clean: bool,
    /// Per net id: whether all of its pads are reached through a checked chain of touching copper.
    pub connected: Vec<bool>,
    /// `swiftroute_check::lone` held, so `connected` means what it says.
    pub roots_ok: bool,
    pub items: usize,
    /// Poured nets whose off-zone pads all reach a via of their own (the rest of the way is the
    /// zone, which KiCad fills and checks). Their `connected` means that, not a checked chain.
    pub fanned: usize,
}

impl Router {
    /// The items of one net's routing: straight runs along x or y as one exact item each, every
    /// 45° step as the box between its ends, each via as a disc on all layers plus its drill, and
    /// each stub from an off-grid pad.
    pub fn pieces(&self, net: usize) -> Vec<Piece> {
        let mut out = Vec::new();
        let n = net as u32;
        let class = self.b.class_of(n);
        let half = self.g.pitch / 2;
        let all = self.b.copper_mask() & COPPER;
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
                let (x, y) = self.g.center(i, j);
                if l != l2 {
                    out.push(Piece {
                        item: Item { net: n, layers: all | VIA, x, y, hw: 0, hh: 0, r: class.via_d / 2, clr: self.b.via_clearance(class.clearance, class.via_d, class.via_drill) },
                        net: n,
                    });
                    out.push(Piece {
                        item: Item { net: n, layers: DRILL, x, y, hw: 0, hh: 0, r: class.via_drill / 2, clr: self.b.hole_clearance },
                        net: n,
                    });
                    k += 1;
                    continue;
                }
                let own = self.nets[net].locked.len();
                let half_at = |k: usize| if w < own { self.b.width(n, l) / 2 } else { self.half_width(net, w - own, k, l) };
                let r = half_at(k);
                if i != i2 && j != j2 {
                    let (x2, y2) = self.g.center(i2, j2);
                    let cx = if x < x2 { x + half } else { x2 + half };
                    let cy = if y < y2 { y + half } else { y2 + half };
                    out.push(Piece {
                        item: Item { net: n, layers: 1 << l, x: cx, y: cy, hw: half, hh: half, r, clr: class.clearance },
                        net: n,
                    });
                    k += 1;
                    continue;
                }
                // A straight run: extend it while the steps keep the same direction.
                let mut e = k + 1;
                while e + 1 < wire.len() {
                    let (a, b, c) = self.g.ijl(wire[e] as usize);
                    let (a2, b2, c2) = self.g.ijl(wire[e + 1] as usize);
                    let same = c == c2 && ((j == j2 && b == b2 && b == j) || (i == i2 && a == a2 && a == i));
                    if !same || half_at(e) != r {
                        break;
                    }
                    e += 1;
                }
                // The box spans every cell of the run, even if a hand-drawn wire turns back.
                let (mut lx, mut hx, mut ly, mut hy) = (x, x, y, y);
                let mut m = k + 1;
                while m <= e {
                    let (a, b, _) = self.g.ijl(wire[m] as usize);
                    let (xa, ya) = self.g.center(a, b);
                    lx = if xa < lx { xa } else { lx };
                    hx = if xa > hx { xa } else { hx };
                    ly = if ya < ly { ya } else { ly };
                    hy = if ya > hy { ya } else { hy };
                    m += 1;
                }
                out.push(Piece {
                    item: Item {
                        net: n,
                        layers: 1 << l,
                        x: (lx + hx) / 2,
                        y: (ly + hy) / 2,
                        hw: (hx - lx) / 2,
                        hh: (hy - ly) / 2,
                        r,
                        clr: class.clearance,
                    },
                    net: n,
                });
                k = e;
            }
            w += 1;
        }
        // Stubs to pads that the wires reach.
        let cells = self.touched(net);
        for &t in &self.nets[net].terms {
            if let Some(stub) = &self.access[t].stub {
                if cells.contains(&stub.cell) {
                    out.extend(stub.items(n, self.b.class_of(n).clearance).into_iter().map(|item| Piece { item, net: n }));
                }
            }
        }
        out
    }

    pub fn all_pieces(&self) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut n = 1;
        while n < self.nets.len() {
            if self.nets[n].status == ROUTED || !self.nets[n].locked.is_empty() {
                let mut p = self.pieces(n);
                out.append(&mut p);
            }
            n += 1;
        }
        out
    }

    /// The checker's verdict on the current routing.
    pub fn verdict(&self) -> Verdict {
        let pieces = self.all_pieces();
        let mut routed = Vec::new();
        for p in &pieces {
            routed.push(p.item);
        }
        let clean = swiftroute_check::clean(&self.b.area, &self.b.fixed, &routed);

        // Connectivity: items are the fixed ones, then the routed ones. One root per net: its
        // first pad. Links come from a search over touching items of the same net; the checker
        // replays them and keeps only those that hold.
        let mut items = Vec::new();
        for f in &self.b.fixed {
            items.push(*f);
        }
        let base = items.len();
        for r in &routed {
            items.push(*r);
        }
        let mut roots = Vec::new();
        let mut links = Vec::new();
        let mut n = 1;
        while n < self.nets.len() {
            let terms = &self.nets[n].terms;
            if !terms.is_empty() {
                let root = self.b.terminals[terms[0]].items[0];
                roots.push(root as u32);
                // Members: the net's pads and routed items.
                let mut members = vec![root];
                let mut f = 0;
                while f < self.b.fixed.len() {
                    if f != root && self.b.fixed[f].net == n as u32 && self.b.fixed[f].layers & COPPER != 0 {
                        members.push(f);
                    }
                    f += 1;
                }
                let mut k = 0;
                while k < pieces.len() {
                    if pieces[k].net == n as u32 {
                        members.push(base + k);
                    }
                    k += 1;
                }
                let mut reached = vec![false; members.len()];
                let mut queue = Vec::new();
                reached[0] = true;
                queue.push(0usize);
                let mut q = 0;
                while q < queue.len() {
                    let a = queue[q];
                    q += 1;
                    let mut b = 0;
                    while b < members.len() {
                        if !reached[b] && swiftroute_check::touch(&items[members[a]], &items[members[b]]) {
                            reached[b] = true;
                            queue.push(b);
                            links.push(Link { from: members[a] as u32, to: members[b] as u32 });
                        }
                        b += 1;
                    }
                }
            }
            n += 1;
        }
        let roots_ok = swiftroute_check::lone(&items, &roots);
        let marks = swiftroute_check::reach(&items, &roots, &links);
        let mut connected = vec![false; self.nets.len()];
        let mut n = 1;
        while n < self.nets.len() {
            let terms = &self.nets[n].terms;
            let mut all = roots_ok && !terms.is_empty();
            for &t in terms {
                for &it in &self.b.terminals[t].items {
                    if !marks[it] {
                        all = false;
                    }
                }
            }
            connected[n] = all;
            n += 1;
        }
        // A poured net that is fanned out: its pads are joined by the zone, which the checker
        // doesn't see. It counts as done when each pad off the zone's layers reaches one of the
        // net's vias by touching copper (each touch decided by the checker's `touch`).
        let mut fanned = 0;
        let mut n = 1;
        while n < self.nets.len() {
            if self.is_fanout(n) && self.nets[n].status == ROUTED {
                let mut ok = true;
                for t in self.fan_terms(n) {
                    if !self.reaches_via(n, t, &pieces) {
                        ok = false;
                    }
                }
                connected[n] = ok;
                if ok {
                    fanned += 1;
                }
            }
            n += 1;
        }
        Verdict { clean, connected, roots_ok, items: routed.len(), fanned }
    }

    fn reaches_via(&self, net: usize, t: usize, pieces: &Vec<Piece>) -> bool {
        let mut items = Vec::new();
        for &it in &self.b.terminals[t].items {
            items.push(self.b.fixed[it]);
        }
        let start = items.len();
        for p in pieces {
            if p.net == net as u32 {
                items.push(p.item);
            }
        }
        let mut reached = vec![false; items.len()];
        let mut queue = Vec::new();
        let mut k = 0;
        while k < start {
            reached[k] = true;
            queue.push(k);
            k += 1;
        }
        let mut q = 0;
        while q < queue.len() {
            let a = queue[q];
            q += 1;
            if a >= start && items[a].layers & VIA != 0 {
                return true;
            }
            let mut b = 0;
            while b < items.len() {
                if !reached[b] && swiftroute_check::touch(&items[a], &items[b]) {
                    reached[b] = true;
                    queue.push(b);
                }
                b += 1;
            }
        }
        false
    }

    /// How many pads of a net the checked chains don't reach.
    pub fn missing(&self, net: usize) -> u64 {
        let lost = self.unreached(net);
        let at = |i: &Item| (i.x as i64 + self.b.origin.0, i.y as i64 + self.b.origin.1, i.layers);
        self.nets[net].terms.iter().filter(|t| self.b.terminals[**t].items.iter().any(|i| lost.contains(&at(&self.b.fixed[*i])))).count() as u64
    }

    /// The pads of a net that the checked chains don't reach, in KiCad mm, with their layer bits.
    pub fn unreached(&self, net: usize) -> Vec<(i64, i64, u32)> {
        let pieces = self.pieces(net);
        let terms = &self.nets[net].terms;
        let mut out = Vec::new();
        if terms.is_empty() {
            return out;
        }
        // Grow from the root over the net's pads and pieces, as `verdict` does.
        let mut items = Vec::new();
        let mut pad_ix = Vec::new();
        for &t in terms {
            for &it in &self.b.terminals[t].items {
                pad_ix.push(items.len());
                items.push(self.b.fixed[it]);
            }
        }
        for p in &pieces {
            items.push(p.item);
        }
        let mut reached = vec![false; items.len()];
        reached[0] = true;
        let mut queue = vec![0usize];
        let mut q = 0;
        while q < queue.len() {
            let a = queue[q];
            q += 1;
            let mut b = 0;
            while b < items.len() {
                if !reached[b] && swiftroute_check::touch(&items[a], &items[b]) {
                    reached[b] = true;
                    queue.push(b);
                }
                b += 1;
            }
        }
        for &k in &pad_ix {
            if !reached[k] {
                let f = items[k];
                out.push((f.x as i64 + self.b.origin.0, f.y as i64 + self.b.origin.1, f.layers));
            }
        }
        out
    }

    /// When the checker refuses: the nets of the routed items that break a clearance, each paired
    /// with what it breaks against (net 0 for a keepout or the board's edge, or a hole).
    pub fn offenders(&self) -> Vec<(u32, u32)> {
        let pieces = self.all_pieces();
        let mut out = Vec::new();
        let mut k = 0;
        while k < pieces.len() {
            let e = &pieces[k].item;
            if !swiftroute_check::placed(&self.b.area, e) {
                out.push((pieces[k].net, 0));
            }
            for f in &self.b.fixed {
                if !swiftroute_check::fine(e, f) {
                    out.push((pieces[k].net, f.net));
                }
            }
            let mut m = k + 1;
            while m < pieces.len() {
                if !swiftroute_check::fine(e, &pieces[m].item) {
                    out.push((pieces[k].net, pieces[m].net));
                }
                m += 1;
            }
            k += 1;
        }
        out
    }
}
