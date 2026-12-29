//! The search: A* on the 3D grid, maze-grown Steiner trees for nets with many pads, and
//! PathFinder's negotiated congestion (McMurchie and Ebeling, 1995) to settle who gets which cells.
//! Every cost here is a heuristic. Nothing in this file has to be right for the output to be safe:
//! `verify.rs` hands the result to the checker.

use crate::board::{Board, ACROSS, DOWN};
use crate::grid::{self, Grid, Maps, Owner, BLOCK};
use crate::hints::Hints;
use crate::text::Rng;
use swiftroute_check::Item;

pub const OPEN: u8 = 0;
pub const ROUTED: u8 = 1;
/// Given up on: no room was left for it after negotiation, or the checker refused it.
pub const FAILED: u8 = 2;
/// No path exists even ignoring other nets: fixed copper or keepouts cut it off.
pub const BLOCKED: u8 = 3;
/// Not routed by request: a pour, or a `skip` hint.
pub const SKIPPED: u8 = 4;
/// At most one pad: nothing to connect.
pub const SINGLE: u8 = 5;

pub fn status_name(s: u8) -> &'static str {
    match s {
        OPEN => "open",
        ROUTED => "routed",
        FAILED => "failed",
        BLOCKED => "blocked",
        SKIPPED => "skipped",
        _ => "single",
    }
}

/// A pad's way onto the grid: the cells inside it, or one nearby cell and a short stub to it.
pub struct Access {
    pub cells: Vec<u32>,
    pub stub: Option<crate::escape::Stub>,
}

pub struct NetRoute {
    /// Each wire is a run of cells: consecutive cells are 8-neighbours on one layer, or the same
    /// place on two layers (a via).
    pub wires: Vec<Vec<u32>>,
    /// Wires that an agent drew. They are never ripped up.
    pub locked: Vec<Vec<u32>>,
    pub status: u8,
    pub claimed: Vec<u32>,
    pub drilled: Vec<u32>,
    /// The cells whose noise fields the net has added (`hum`).
    pub noisy_cells: Vec<u32>,
    /// Half-widths of the steps of each wire, where `widen` grew them.
    pub wide: Vec<Vec<u32>>,
    /// Index into `board.terminals` for each pad of this net.
    pub terms: Vec<usize>,
    pub why: String,
}

#[derive(Clone)]
pub struct Params {
    pub seed: u64,
    pub via_cost: u64,
    /// Extra cost, in percent, of a step against a layer's preferred direction.
    pub wrong_dir: u64,
    /// The present-congestion factor, in percent, and its growth per iteration.
    pub pres: u64,
    pub pres_growth: u64,
    pub hist_step: u32,
    pub max_iters: u32,
    pub stall_limit: u32,
    pub noise_cost: u64,
    /// Price, in percent of a step, of running where another net wants to grow wide.
    pub room_cost: u64,
    /// The cost, in percent, of a cell that hugs the partner of a differential pair.
    pub couple_pct: u64,
    /// 0 keeps each layer's direction, 1 swaps them, 2 ignores them.
    pub dir_mode: u8,
    /// Rip-up repair: rounds over the incomplete nets, and how many nets one try may rip.
    pub rip_rounds: u32,
    pub rip_victims: u32,
    /// 1: a routed net that clashes reroutes only its clashing wires and what hangs off them, as
    /// Freerouting reroutes connections; 0: the whole net, as PathFinder does.
    pub incremental: u32,
    /// Rip-up repair: iterations of the local negotiation among a stuck net and the nets it
    /// crosses (0: refit the ripped nets through free room only).
    pub local_iters: u32,
    /// Via trimming after the repairs: each complete net is routed again alone, other nets as
    /// walls, with vias this many times dearer, and kept if it needs fewer vias. 0 turns it off.
    pub via_trim: u64,
    /// In via trimming: whether the history cost of negotiation still counts (1) or not (0).
    pub trim_hist: u32,
    /// In via trimming: the wrong-direction surcharge, in percent, in place of `wrong_dir`.
    pub trim_wrong: u64,
    /// Rounds of `shake`, the group moves that save vias after trimming. 0 turns it off.
    pub shake: u32,
    /// The most other nets one `shake` move may disturb.
    pub shake_victims: u32,
    /// The most work `shake` may do, in millions of cells looked at: it only saves vias, and on a crowded
    /// board of many layers it could take ten times as long as all the rest.
    pub shake_work: u64,
    /// The price, in percent of its length, of a differential pair's track that runs apart from its
    /// partner. 0 leaves pairs as the negotiation laid them.
    pub pair: u64,
}

impl Params {
    pub fn default() -> Params {
        Params {
            seed: 1,
            via_cost: 3200,
            wrong_dir: 60,
            pres: 50,
            pres_growth: 120,
            hist_step: 100,
            max_iters: 200,
            stall_limit: 60,
            noise_cost: 100,
            room_cost: 100,
            couple_pct: 55,
            dir_mode: 0,
            rip_rounds: 3,
            rip_victims: 3,
            incremental: 1,
            local_iters: 30,
            via_trim: 4,
            trim_hist: 1,
            trim_wrong: 5,
            shake: 6,
            shake_victims: 3,
            shake_work: 600,
            pair: 150,
        }
    }
}

pub struct Router {
    pub b: Board,
    pub g: Grid,
    pub maps: Maps,
    /// Per victim (see `Maps::claim`) and cell: how many nets' copper would clash with that
    /// victim's centre there. Index `victim * cells + cell`.
    pub claims: Vec<u16>,
    pub victims: usize,
    /// Drill room taken by the vias of the net being routed now (per plane cell), so that its
    /// own vias keep hole clearance from each other; cleared after each net.
    /// For each class, layer, victim and step direction ((dj + 1) * 3 + di + 1): the claim
    /// offsets that the cell one step back doesn't cover. Direction 4 (no step) has them all.
    edge: Vec<Vec<(i32, i32)>>,
    own_drill: Vec<u16>,
    own_list: Vec<u32>,
    pub hist: Vec<u32>,
    /// The fields of loud nets, which soft nets pay for, and of soft nets, which loud ones do.
    pub noise: Vec<u32>,
    pub hush: Vec<u32>,
    /// Room that nets with much current want beside their tracks.
    pub room: Vec<u16>,
    /// Per net: what `make_squeeze` says.
    pub squeeze: Vec<Vec<u8>>,
    pub spreads: Vec<Vec<crate::elec::Spread>>,
    pub couple: Vec<u8>,
    /// For the partner of a pair: what a step outside the cells in `couple` costs, in percent. 0 otherwise.
    pub off_lane: u64,
    pub drills: Vec<u16>,
    pub extra: Vec<u32>,
    stamp: Vec<u32>,
    epoch: u32,
    pub nets: Vec<NetRoute>,
    pub access: Vec<Access>,
    /// Per net: whether fixed copper or the board's edge keeps some of its pads apart (`find_parts`).
    pub parts: Vec<Parts>,
    /// Per terminal of a net in parts: which part it is in, from 1; 0 if nothing leads to it.
    part: Vec<u32>,
    /// How many pads the net being routed has tried to grow from.
    roots_tried: usize,
    /// Cells that the searches have looked at so far: work, counted so that it is the same on every machine.
    pub work: u64,
    /// When the present stage of a run with `--time` is over.
    pub until: Option<std::time::Instant>,
    pub p: Params,
    pub hints: Hints,
    pub iter: u32,
    pub best: usize,
    pub since_best: u32,
    /// Set while repairing: a cell or via another net's copper already claims is a wall, not a
    /// cost, so whatever is found clashes with nothing.
    pub hard: bool,
    /// Set by via trimming when history cost should not count.
    skip_hist: bool,
    /// Set by `shake`: a net that finds no way near its pads doesn't search the whole board.
    pub near_only: bool,
    /// The most a path may cost; the search gives up beyond it.
    pub limit: u64,
    /// The most a whole net may cost when rerouted, in `shake`; sets `limit`.
    budget: u64,
    /// During a local negotiation, the claims of the nets taking part (indexed as `claims`): with
    /// `hard`, only claims beyond these are walls, so those nets may still share and negotiate.
    local: Vec<u16>,
    local_on: bool,
    // Scratch for the search.
    nodes: Vec<Node>,
    target: Vec<u32>,
    search_epoch: u32,
    heap: Queue,
}

/// What `find_parts` knows about a net.
#[derive(Clone, Copy, PartialEq)]
pub enum Parts {
    Unknown,
    /// A track could join all its pads, if no other net were there.
    One,
    /// It can't: each part gets a tree of its own. Some part is only a boxed-in pad, which another grid may free.
    Pocket,
    /// The same, and each part is a good piece of the board, as with two boards in one file: no grid helps.
    Boards,
}

const NONE: u32 = u32::MAX;
const ORTH: u64 = 100;
const DIAG: u64 = 141;

/// The search's record of a cell: valid when `seen` is the current epoch.
#[derive(Clone, Copy)]
struct Node {
    cost: u64,
    from: u32,
    seen: u32,
}

/// A lower bound on the price from a cell to the nearest target, for the search.
struct Bound {
    boxes: Vec<(usize, usize, usize, usize)>,
    /// Per layer, the least price of a step across, down and aslant, staying on that layer.
    on: Vec<(u64, u64, u64)>,
    /// The same, over all layers.
    any: (u64, u64, u64),
    /// Per layer, the vias a way must pay for if it leaves the layer.
    leave: Vec<u64>,
    on_target: Vec<bool>,
}

impl Bound {
    fn new(step: &Vec<[u64; 9]>, on_target: &Vec<bool>, via: u64, boxes: Vec<(usize, usize, usize, usize)>) -> Bound {
        let least = |a: u64, b: u64| if a < b { a } else { b };
        let mut on = Vec::new();
        let mut any = (u64::MAX, u64::MAX, u64::MAX);
        let mut count = 0;
        for s in step {
            // Going straight can also be done aslant, and a slant step as two straight ones.
            let slant = least(least(s[0], s[2]), least(s[6], s[8]));
            let across = least(least(s[3], s[5]), slant);
            let down = least(least(s[1], s[7]), slant);
            let e = (across, down, least(slant, across + down));
            on.push(e);
            any = (least(any.0, e.0), least(any.1, e.1), least(any.2, e.2));
        }
        for &t in on_target {
            if t {
                count += 1;
            }
        }
        // From a target layer: out and back, two vias, unless another layer has targets too.
        // From any other layer: at least one.
        let mut leave = Vec::new();
        for &t in on_target {
            leave.push(if t && count == 1 { 2 * via } else { via });
        }
        Bound { boxes, on, any, leave, on_target: on_target.clone() }
    }

    fn at(&self, i: usize, j: usize, l: usize) -> u64 {
        let mut best = u64::MAX;
        for b in &self.boxes {
            let dx = if i < b.0 { b.0 - i } else if i > b.2 { i - b.2 } else { 0 } as u64;
            let dy = if j < b.1 { b.1 - j } else if j > b.3 { j - b.3 } else { 0 } as u64;
            let mut h = self.leave[l] + way(dx, dy, self.any);
            if self.on_target[l] {
                let stay = way(dx, dy, self.on[l]);
                if stay < h {
                    h = stay;
                }
            }
            if h < best {
                best = h;
            }
        }
        if best == u64::MAX { 0 } else { best }
    }
}

fn way(dx: u64, dy: u64, e: (u64, u64, u64)) -> u64 {
    if dx < dy { dx * e.2 + (dy - dx) * e.1 } else { dy * e.2 + (dx - dy) * e.0 }
}

/// A queue for a search that takes cells in rising price: an entry's bucket is the highest bit in
/// which its price differs from the last one taken. Prices are kept to 1/16 of a step's percent
/// (`GRAIN`), which costs a path nothing that matters, and within a bucket the newest comes first,
/// so the search runs ahead instead of filling ties.
struct Queue {
    buckets: Vec<Vec<(u32, u32)>>,
    last: u32,
    /// Which buckets hold something: bit b for bucket b.
    held: u64,
}

const GRAIN: u32 = 4;
/// Entries of room that a bucket keeps between searches. One search over a whole board can fill it with millions.
const KEEP: usize = 1 << 14;

impl Queue {
    fn new() -> Queue {
        let mut buckets = Vec::new();
        let mut b = 0;
        while b < 33 {
            buckets.push(Vec::new());
            b += 1;
        }
        Queue { buckets, last: 0, held: 0 }
    }

    fn clear(&mut self) {
        for b in self.buckets.iter_mut() {
            b.clear();
            b.shrink_to(KEEP);
        }
        self.last = 0;
        self.held = 0;
    }

    fn push(&mut self, price: u64, c: u32) {
        let mut key = (price >> GRAIN).min(u32::MAX as u64 - 1) as u32;
        if key < self.last {
            key = self.last;
        }
        let b = 32 - (key ^ self.last).leading_zeros() as usize;
        self.buckets[b].push((key, c));
        self.held |= 1u64 << b;
    }

    fn pop(&mut self) -> Option<(u64, u32)> {
        if self.held == 0 {
            return None;
        }
        if self.held & 1 == 0 {
            // Bucket 0 (price = last) is empty: move up to the lowest price left.
            let b = self.held.trailing_zeros() as usize;
            let mut moved = std::mem::take(&mut self.buckets[b]);
            self.held &= !(1u64 << b);
            let mut low = u32::MAX;
            for e in &moved {
                if e.0 < low {
                    low = e.0;
                }
            }
            self.last = low;
            for e in &moved {
                let b = 32 - (e.0 ^ low).leading_zeros() as usize;
                self.buckets[b].push(*e);
                self.held |= 1u64 << b;
            }
            moved.clear();
            self.buckets[b] = moved; // keep its room
        }
        let e = self.buckets[0].pop();
        if self.buckets[0].is_empty() {
            self.held &= !1;
        }
        match e {
            Some((key, c)) => Some(((key as u64) << GRAIN, c)),
            None => None,
        }
    }
}

/// Nets with more pads than this grow from the next pad to the tree. The other way round, a search spreads
/// around all of the net's copper to find the nearest pad: on a ground net of 158 pads that was 40 times the
/// work.
const MANY: usize = 8;

/// Which pad of a net of many is nearest to its tree, by distance.
struct Spreading {
    pads: Vec<(usize, usize)>,
    far: Vec<u64>,
}

impl Spreading {
    fn new(r: &Router, terms: &Vec<usize>, tree: &Vec<u32>) -> Spreading {
        let mut s = Spreading { pads: Vec::new(), far: Vec::new() };
        if terms.len() > MANY {
            for &t in terms {
                let f = &r.b.fixed[r.b.terminals[t].items[0]];
                s.pads.push(r.g.nearest(f.x, f.y));
                s.far.push(u64::MAX);
            }
            s.add(r, tree);
        }
        s
    }

    fn add(&mut self, r: &Router, cells: &Vec<u32>) {
        for (p, far) in self.pads.iter().zip(self.far.iter_mut()) {
            for &c in cells {
                let (i, j, _) = r.g.ijl(c as usize);
                *far = (*far).min(absdiff(i, p.0).pow(2) + absdiff(j, p.1).pow(2));
            }
        }
    }

    fn next(&self, done: &[bool], skipped: &[bool]) -> Option<usize> {
        (0..self.pads.len()).filter(|k| !done[*k] && !skipped[*k]).min_by_key(|k| self.far[*k])
    }
}

fn absdiff(a: usize, b: usize) -> u64 {
    if a < b { (b - a) as u64 } else { (a - b) as u64 }
}

/// Which wires of a net without locked ones touch each other, its roots and its pads: says fast what a cut
/// leaves joined, as `still_joined` and `pads_reached` do.
struct Links {
    /// Wires through one cell, for each cell that several share.
    spots: Vec<Vec<u32>>,
    /// The spots on each wire.
    on: Vec<Vec<u32>>,
    /// Wires that touch a root pad.
    first: Vec<u32>,
    /// The wires at each pad that isn't joined without any.
    pads: Vec<Vec<u32>>,
    free: usize,
}

impl Links {
    fn new(r: &Router, net: usize) -> Links {
        let n = &r.nets[net];
        let mut at: Vec<(u32, u32)> = n.wires.iter().enumerate().flat_map(|(k, w)| w.iter().map(move |c| (*c, k as u32))).collect();
        at.sort_unstable();
        at.dedup();
        let through = |c: u32| at[at.partition_point(|x| x.0 < c)..].iter().take_while(move |x| x.0 == c).map(|x| x.1);
        let mut on = vec![Vec::new(); n.wires.len()];
        let mut spots: Vec<Vec<u32>> = Vec::new();
        for group in at.chunk_by(|x, y| x.0 == y.0).filter(|g| g.len() > 1) {
            group.iter().for_each(|x| on[x.1 as usize].push(spots.len() as u32));
            spots.push(group.iter().map(|x| x.1).collect());
        }
        let roots = r.roots(net);
        let mut ground: Vec<u32> = (0..roots.len()).filter(|k| roots[*k]).flat_map(|k| r.access[n.terms[k]].cells.iter().copied()).collect();
        ground.sort_unstable();
        let first = ground.iter().flat_map(|c| through(*c)).collect();
        let joined = |k: usize| roots[k] || r.access[n.terms[k]].cells.iter().any(|c| has(&ground, *c));
        let pads: Vec<Vec<u32>> = (0..roots.len()).filter(|k| !joined(*k)).map(|k| r.access[n.terms[k]].cells.iter().flat_map(|c| through(*c)).collect()).collect();
        Links { spots, on, first, free: roots.len() - pads.len(), pads }
    }

    fn joined(&self, gone: &[bool]) -> Vec<bool> {
        let mut keep = vec![false; self.on.len()];
        let mut met = vec![false; self.spots.len()];
        let mut todo = self.first.clone();
        while let Some(k) = todo.pop() {
            let k = k as usize;
            if gone[k] || std::mem::replace(&mut keep[k], true) {
                continue;
            }
            for &s in &self.on[k] {
                if !std::mem::replace(&mut met[s as usize], true) {
                    todo.extend(&self.spots[s as usize]);
                }
            }
        }
        keep
    }

    fn pads_reached(&self, keep: &[bool]) -> usize {
        self.free + self.pads.iter().filter(|p| p.iter().any(|k| keep[*k as usize])).count()
    }
}

impl Router {
    pub fn new(b: Board, p: Params, hints: Hints) -> Router {
        let g = Grid::new(&b);
        let maps = grid::build(&b, &g);
        let cells = g.cells();
        let plane = g.plane();
        let b_classes = b.classes.len();
        let (net_count, term_count) = (b.nets.len(), b.terminals.len());
        let mut nets = Vec::new();
        let mut n = 0;
        while n < b.nets.len() {
            nets.push(NetRoute {
                wires: Vec::new(),
                locked: Vec::new(),
                status: OPEN,
                claimed: Vec::new(),
                drilled: Vec::new(),
                noisy_cells: Vec::new(),
                wide: Vec::new(),
                terms: Vec::new(),
                why: String::new(),
            });
            n += 1;
        }
        let mut t = 0;
        while t < b.terminals.len() {
            let net = b.terminals[t].net as usize;
            nets[net].terms.push(t);
            t += 1;
        }
        let mut r = Router {
            b,
            g,
            maps,
            claims: vec![0; cells * 2 * b_classes],
            victims: 2 * b_classes,
            edge: Vec::new(),
            own_drill: vec![0; plane],
            own_list: Vec::new(),
            hist: vec![0; cells],
            noise: vec![0; cells],
            hush: vec![0; cells],
            room: vec![0; cells],
            squeeze: Vec::new(),
            spreads: Vec::new(),
            couple: vec![0; cells],
            off_lane: 0,
            drills: vec![0; plane],
            extra: vec![0; cells],
            stamp: vec![0; cells],
            epoch: 0,
            nets,
            access: Vec::new(),
            parts: vec![Parts::Unknown; net_count],
            part: vec![0; term_count],
            roots_tried: 0,
            work: 0,
            until: None,
            p,
            hints,
            iter: 0,
            best: usize::MAX,
            since_best: 0,
            hard: false,
            skip_hist: false,
            near_only: false,
            limit: u64::MAX,
            budget: u64::MAX,
            local: Vec::new(),
            local_on: false,
            nodes: vec![Node { cost: 0, from: NONE, seen: 0 }; cells],
            target: vec![0; cells],
            search_epoch: 0,
            heap: Queue::new(),
        };
        r.make_edges();
        r.make_spreads();
        r.hum_fixed();
        r.make_squeeze();
        r.apply_static_hints();
        r.find_access();
        let mut n = 1;
        while n < r.nets.len() {
            if r.nets[n].terms.len() <= 1 {
                r.nets[n].status = SINGLE;
            }
            if r.b.class_of(n as u32).pour || r.b.nets[n].pour {
                if r.fan_terms(n).is_empty() {
                    r.nets[n].status = SKIPPED;
                    r.nets[n].why = String::from("connected by a copper pour");
                } else {
                    // Pads on layers without the net's zone: each gets a via down to it.
                    r.nets[n].status = OPEN;
                }
            }
            n += 1;
        }
        r
    }

    /// Lets go of the large maps once a board is routed. What was routed can still be judged and written.
    pub fn shrink(&mut self) {
        self.maps = Maps { allow: Vec::new(), step: Vec::new(), via_allow: Vec::new(), claim: Vec::new(), via_claim: Vec::new(), drill_claim: Vec::new() };
        self.claims = Vec::new();
        self.stamp = Vec::new();
        self.nodes = Vec::new();
        self.target = Vec::new();
        self.local = Vec::new();
        self.noise = Vec::new();
        self.hush = Vec::new();
        self.room = Vec::new();
        self.extra = Vec::new();
    }

    /// Other nets' copper that a track of `net` centred at cell c would clash with (plus `net`'s own,
    /// if it is claimed).
    pub fn load(&self, net: u32, c: usize) -> u64 {
        self.claims[2 * self.class(net) * self.g.cells() + c] as u64
    }

    /// The same for a via of `net`, on the cell's layer.
    pub fn via_load(&self, net: u32, c: usize) -> u64 {
        self.claims[(2 * self.class(net) + 1) * self.g.cells() + c] as u64
    }

    pub fn class(&self, net: u32) -> usize {
        self.b.nets[net as usize].class
    }

    pub fn usable(&self, net: u32, c: usize) -> bool {
        let a = self.maps.allow[self.class(net)][c];
        a == 0 || a == net as Owner
    }

    /// Whether `net` may step from cell c by (di, dj) on its layer: the step's copper keeps clear of
    /// fixed copper of other nets.
    pub fn step_ok(&self, net: u32, c: usize, di: i64, dj: i64) -> bool {
        match grid::step_key(&self.g, c, di, dj) {
            Some(key) => {
                let a = self.maps.step[self.class(net)][key];
                a == 0 || a == net as Owner
            }
            None => false,
        }
    }

    /// How many cells, steps and vias of a wire clash with fixed copper of other nets.
    pub fn wire_faults(&self, net: u32, cells: &Vec<u32>) -> usize {
        let mut bad = 0;
        let mut k = 0;
        while k < cells.len() {
            let c = cells[k] as usize;
            if !self.usable(net, c) {
                bad += 1;
            }
            if k + 1 < cells.len() {
                let d = cells[k + 1] as usize;
                let (i, j, l) = self.g.ijl(c);
                let (i2, j2, l2) = self.g.ijl(d);
                if l != l2 {
                    if !self.via_ok(net, j * self.g.nx + i) {
                        bad += 1;
                    }
                } else if !self.step_ok(net, c, i2 as i64 - i as i64, j2 as i64 - j as i64) {
                    bad += 1;
                }
            }
            k += 1;
        }
        bad
    }

    pub fn via_ok(&self, net: u32, plane: usize) -> bool {
        let a = self.maps.via_allow[self.class(net)][plane];
        (a == 0 || a == net as Owner) && self.drills[plane] == 0 && self.own_drill[plane] == 0
    }

    /// Hints that change the maps: blocked regions and cost regions.
    fn apply_static_hints(&mut self) {
        // Pour guards: block the cells whose centres lie inside a guard box, on its layers, for
        // tracks. A via may still pass through such a cell's layer without ending there.
        let mut k = 0;
        while k < self.b.guards.len() {
            let (layers, x, y, hw, hh) = self.b.guards[k];
            let (x0, y0) = self.b.grid0;
            let p = self.g.pitch;
            if x + hw >= x0 && y + hh >= y0 {
                let lo_x = if x >= hw + x0 { (x - hw - x0 + p - 1) / p } else { 0 };
                let lo_y = if y >= hh + y0 { (y - hh - y0 + p - 1) / p } else { 0 };
                let hi_x = (x + hw - x0) / p;
                let hi_y = (y + hh - y0) / p;
                let mut l = 0;
                while l < self.g.nl {
                    if layers & (1u32 << l) != 0 {
                        let mut j = lo_y as usize;
                        while j <= hi_y as usize && j < self.g.ny {
                            let mut i = lo_x as usize;
                            while i <= hi_x as usize && i < self.g.nx {
                                let at = self.g.at(i, j, l);
                                let mut c = 0;
                                while c < self.maps.allow.len() {
                                    self.maps.allow[c][at] = BLOCK;
                                    c += 1;
                                }
                                i += 1;
                            }
                            j += 1;
                        }
                    }
                    l += 1;
                }
            }
            k += 1;
        }
        let mut k = 0;
        while k < self.hints.blocks.len() {
            let (layer, i0, j0, i1, j1) = self.hints.blocks[k];
            let mut l = 0;
            while l < self.g.nl {
                if layer < 0 || layer as usize == l {
                    let mut j = j0;
                    while j <= j1 && j < self.g.ny {
                        let mut i = i0;
                        while i <= i1 && i < self.g.nx {
                            let at = self.g.at(i, j, l);
                            let mut c = 0;
                            while c < self.maps.allow.len() {
                                self.maps.allow[c][at] = BLOCK;
                                c += 1;
                            }
                            i += 1;
                        }
                        j += 1;
                    }
                }
                l += 1;
            }
            k += 1;
        }
        let mut k = 0;
        while k < self.hints.avoids.len() {
            let a = &self.hints.avoids[k];
            if a.net == 0 {
                let mut l = 0;
                while l < self.g.nl {
                    if a.layer < 0 || a.layer as usize == l {
                        let mut j = a.j0;
                        while j <= a.j1 && j < self.g.ny {
                            let mut i = a.i0;
                            while i <= a.i1 && i < self.g.nx {
                                let at = self.g.at(i, j, l);
                                self.extra[at] = self.extra[at].saturating_add(a.cost);
                                i += 1;
                            }
                            j += 1;
                        }
                    }
                    l += 1;
                }
            }
            k += 1;
        }
    }

    /// For each pad, the grid cells inside it that its net may use, or failing that a stub to one
    /// nearby (escape.rs).
    fn find_access(&mut self) {
        let mut t = 0;
        while t < self.b.terminals.len() {
            let net = self.b.terminals[t].net;
            let mut cells = Vec::new();
            // Cells whose centre is well inside the copper (by a quarter of its narrow half-side
            // in each direction), so a track's end is clearly on the pad; edge cells only if no
            // cell is that deep.
            let mut edge = Vec::new();
            let items = self.b.terminals[t].items.clone();
            for &it in &items {
                let f = self.b.fixed[it];
                let mut l = 0;
                while l < self.g.nl {
                    // The cell's centre must lie on the pad's copper, as KiCad wants a track's end
                    // inside the pad. (The checker's `touch` is looser: copper touching copper.)
                    let reach = f.r;
                    let (i0, j0, i1, j1) = self.g.span(f.x, f.y, f.hw, f.hh, reach);
                    if f.layers & (1 << l) != 0 {
                        let mut j = j0;
                        while j <= j1 {
                            let mut i = i0;
                            while i <= i1 {
                                let (x, y) = self.g.center(i, j);
                                // The centre lies on the item's copper: within its box grown by r.
                                let dx = (if x < f.x { f.x - x } else { x - f.x }).saturating_sub(f.hw) as u128;
                                let dy = (if y < f.y { f.y - y } else { y - f.y }).saturating_sub(f.hh) as u128;
                                let inside = dx * dx + dy * dy <= (reach as u128) * (reach as u128);
                                let at = self.g.at(i, j, l);
                                if inside && self.usable(net, at) {
                                    let m = ((if f.hw < f.hh { f.hw } else { f.hh }) + f.r) / 4;
                                    let deep = on_copper(&f, x + m, y) && on_copper(&f, x.saturating_sub(m), y)
                                        && on_copper(&f, x, y + m) && on_copper(&f, x, y.saturating_sub(m));
                                    let list = if deep { &mut cells } else { &mut edge };
                                    let mut dup = false;
                                    for &c in list.iter() {
                                        if c == at as u32 {
                                            dup = true;
                                        }
                                    }
                                    if !dup {
                                        list.push(at as u32);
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
            if cells.is_empty() {
                cells = edge;
            }
            self.access.push(Access { cells, stub: None });
            t += 1;
        }
        self.find_stubs();
    }

    // ---- Claims: the cells each routed net keeps other nets out of.

    /// The cells a net's copper covers: its wires, the corners of its 45° steps, and its vias on
    /// every layer.
    pub fn touched(&self, net: usize) -> Vec<u32> {
        let mut out = Vec::new();
        for wire in &self.nets[net].locked {
            self.wire_touched(wire, &mut out);
        }
        for wire in &self.nets[net].wires {
            self.wire_touched(wire, &mut out);
        }
        out
    }

    /// Appends the cells one wire covers: its own, every layer where it changes layer, and both
    /// corner cells of a diagonal step.
    pub fn wire_touched(&self, wire: &Vec<u32>, out: &mut Vec<u32>) {
        let mut k = 0;
        while k < wire.len() {
            let c = wire[k] as usize;
            out.push(c as u32);
            if k + 1 < wire.len() {
                let d = wire[k + 1] as usize;
                let (i, j, l) = self.g.ijl(c);
                let (i2, j2, l2) = self.g.ijl(d);
                if l != l2 {
                    let mut m = 0;
                    while m < self.g.nl {
                        out.push(self.g.at(i, j, m) as u32);
                        m += 1;
                    }
                } else if i != i2 && j != j2 {
                    out.push(self.g.at(i2, j, l) as u32);
                    out.push(self.g.at(i, j2, l) as u32);
                }
            }
            k += 1;
        }
    }

    /// The plane cells where this net has vias.
    pub fn vias(&self, net: usize) -> Vec<u32> {
        let mut out = Vec::new();
        let mut w = 0;
        let total = self.nets[net].wires.len() + self.nets[net].locked.len();
        while w < total {
            let wire = if w < self.nets[net].locked.len() {
                &self.nets[net].locked[w]
            } else {
                &self.nets[net].wires[w - self.nets[net].locked.len()]
            };
            let mut k = 0;
            while k + 1 < wire.len() {
                let (i, j, l) = self.g.ijl(wire[k] as usize);
                let (_, _, l2) = self.g.ijl(wire[k + 1] as usize);
                if l != l2 {
                    let p = (j * self.g.nx + i) as u32;
                    let mut seen = false;
                    for &q in &out {
                        if q == p {
                            seen = true;
                        }
                    }
                    if !seen {
                        out.push(p);
                    }
                }
                k += 1;
            }
            w += 1;
        }
        out
    }

    /// Claims a cell for victim map `v`, once in each epoch.
    fn mark(&mut self, v: usize, cell: usize, list: &mut Vec<u32>) {
        let a = v * self.g.cells() + cell;
        if self.stamp[cell] != self.epoch {
            self.stamp[cell] = self.epoch;
            self.claims[a] = self.claims[a].saturating_add(1);
            list.push(a as u32);
        }
    }

    /// Fills `edge` from the claim offsets.
    fn make_edges(&mut self) {
        let mut k = 0;
        while k < self.b.classes.len() {
            let mut l = 0;
            while l < self.g.nl {
                let mut v = 0;
                while v < self.victims {
                    let mut dir = 0;
                    while dir < 9 {
                        let di = (dir % 3) as i32 - 1;
                        let dj = (dir / 3) as i32 - 1;
                        let mut out = Vec::new();
                        for &(x, y) in &self.maps.claim[k][l][v] {
                            // The same spot, seen from the cell one step back.
                            let old = (x + di, y + dj);
                            let mut covered = false;
                            if dir != 4 {
                                for &o in &self.maps.claim[k][l][v] {
                                    if o == old {
                                        covered = true;
                                        break;
                                    }
                                }
                            }
                            if !covered {
                                out.push((x, y));
                            }
                        }
                        self.edge.push(out);
                        dir += 1;
                    }
                    v += 1;
                }
                l += 1;
            }
            k += 1;
        }
    }

    /// A fresh epoch for `mark`.
    fn turn(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.epoch = 1;
            self.stamp.iter_mut().for_each(|s| *s = 0);
        }
    }

    pub fn add_claims(&mut self, net: usize) {
        let k = self.class(net as u32);
        let mut list = Vec::new();
        let touched = self.touched(net);
        let vias = self.vias(net);
        let (nx, ny) = (self.g.nx as i64, self.g.ny as i64);
        let inside = |i: i64, j: i64| i >= 0 && j >= 0 && i < nx && j < ny;
        // One victim map after the other, so that one map of stamps does for all.
        for v in 0..self.victims {
            self.turn();
            // Neighbouring cells of a wire claim nearly the same surroundings, so after a step only
            // the offsets the last cell didn't cover are new. `edge` holds those for each direction.
            let mut last: Option<(usize, usize, usize)> = None;
            for &t in &touched {
                let (i, j, l) = self.g.ijl(t as usize);
                let mut dir = 4; // the whole disc
                if let Some((i0, j0, l0)) = last {
                    let di = i as i64 - i0 as i64;
                    let dj = j as i64 - j0 as i64;
                    if l == l0 && di >= -1 && di <= 1 && dj >= -1 && dj <= 1 {
                        dir = ((dj + 1) * 3 + di + 1) as usize;
                    }
                }
                if dir == 4 && last == Some((i, j, l)) {
                    continue;
                }
                last = Some((i, j, l));
                let slot = ((k * self.g.nl + l) * self.victims + v) * 9 + dir;
                for o in 0..self.edge[slot].len() {
                    let (di, dj) = self.edge[slot][o];
                    let (ii, jj) = (i as i64 + di as i64, j as i64 + dj as i64);
                    if inside(ii, jj) {
                        self.mark(v, self.g.at(ii as usize, jj as usize, l), &mut list);
                    }
                }
            }
            for &p in &vias {
                let (i, j) = (p as i64 % nx, p as i64 / nx);
                for l in 0..self.g.nl {
                    for o in 0..self.maps.via_claim[k][l][v].len() {
                        let (di, dj) = self.maps.via_claim[k][l][v][o];
                        let (ii, jj) = (i + di as i64, j + dj as i64);
                        if inside(ii, jj) {
                            self.mark(v, self.g.at(ii as usize, jj as usize, l), &mut list);
                        }
                    }
                }
            }
        }
        let mut drilled = Vec::new();
        for &p in &vias {
            for &(di, dj) in &self.maps.drill_claim[k] {
                let (ii, jj) = (p as i64 % nx + di as i64, p as i64 / nx + dj as i64);
                if inside(ii, jj) {
                    drilled.push((jj * nx + ii) as u32);
                }
            }
        }
        for &d in &drilled {
            self.drills[d as usize] = self.drills[d as usize].saturating_add(1);
        }
        self.hum(net, &touched, true);
        self.nets[net].claimed = list;
        self.nets[net].drilled = drilled;
        self.nets[net].noisy_cells = touched;
    }

    pub fn remove_claims(&mut self, net: usize) {
        let list = std::mem::take(&mut self.nets[net].claimed);
        for &c in &list {
            self.claims[c as usize] = self.claims[c as usize].saturating_sub(1);
        }
        let list = std::mem::take(&mut self.nets[net].drilled);
        for &c in &list {
            self.drills[c as usize] = self.drills[c as usize].saturating_sub(1);
        }
        let list = std::mem::take(&mut self.nets[net].noisy_cells);
        self.hum(net, &list, false);
    }

    /// Rips up a net's unlocked wires.
    pub fn rip(&mut self, net: usize) {
        self.remove_claims(net);
        self.nets[net].wires = Vec::new();
        if !self.nets[net].locked.is_empty() {
            self.add_claims(net);
        }
    }

    /// The cells of `net` that another net also claims.
    pub fn clashes(&self, net: usize) -> Vec<u32> {
        let mut out = Vec::new();
        if self.nets[net].claimed.is_empty() {
            return out;
        }
        let n = net as u32;
        for &t in &self.touched(net) {
            if self.load(n, t as usize) >= 2 {
                out.push(t);
            }
        }
        for &p in &self.vias(net) {
            let i = p as usize % self.g.nx;
            let j = p as usize / self.g.nx;
            let mut l = 0;
            while l < self.g.nl {
                let at = self.g.at(i, j, l);
                if self.via_load(n, at) >= 2 {
                    out.push(at as u32);
                }
                l += 1;
            }
        }
        out
    }

    // ---- The search

    pub fn step_base(&self, net: u32, k: usize, l: usize, di: i64, dj: i64) -> u64 {
        let diag = di != 0 && dj != 0;
        let mut base = if diag { DIAG } else { ORTH };
        let mut dir = self.b.layers[l].dir;
        if self.p.dir_mode == 1 {
            dir = if dir == ACROSS { DOWN } else if dir == DOWN { ACROSS } else { dir };
        } else if self.p.dir_mode == 2 {
            dir = 0;
        }
        if (dir == ACROSS && dj != 0) || (dir == DOWN && di != 0) {
            base = base * (100 + if diag { self.p.wrong_dir / 2 } else { self.p.wrong_dir }) / 100;
        }
        base = base * self.b.classes[k].layer_cost[l] as u64 / 100;
        if !self.b.nets[net as usize].price.is_empty() {
            base = base * self.b.nets[net as usize].price[l] / 100;
        }
        base * self.hints.layer_pct(net, l) / 100
    }

    /// The cheapest path from any source to any marked target, inside the window. The heuristic is
    /// the octile distance to the targets' bounding box, which never overestimates.
    pub fn search(&mut self, net: u32, sources: &Vec<u32>, targets: &Vec<u32>, window: (usize, usize, usize, usize)) -> Option<Vec<u32>> {
        self.search_epoch = self.search_epoch.wrapping_add(2);
        if self.search_epoch == 0 {
            self.search_epoch = 2;
            let mut k = 0;
            while k < self.nodes.len() {
                self.nodes[k].seen = 0;
                self.target[k] = 0;
                k += 1;
            }
        }
        // A node is open when `seen` is `ep` (even), taken when it is `ep + 1`.
        let ep = self.search_epoch;
        let (wi0, wj0, wi1, wj1) = window;
        let nx = self.g.nx;
        let nl = self.g.nl;
        let cells = self.g.cells();
        let plane_cells = nx * self.g.ny;
        let k = self.class(net);
        // What a step costs on each layer before congestion, by direction as in `edge`.
        let mut step = vec![[0u64; 9]; nl];
        let mut l = 0;
        while l < nl {
            let mut d = 0;
            while d < 9 {
                if d != 4 {
                    step[l][d] = self.step_base(net, k, l, d as i64 % 3 - 1, d as i64 / 3 - 1);
                }
                d += 1;
            }
            l += 1;
        }
        let via_base = self.p.via_cost * self.hints.via_pct(net) / 100;
        // Targets, as boxes around each group of cells that lie together.
        let mut boxes: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut on_target = vec![false; nl];
        for &t in targets {
            self.target[t as usize] = ep;
            let (i, j, l) = self.g.ijl(t as usize);
            on_target[l] = true;
            let mut put = false;
            for b in boxes.iter_mut() {
                if i + 4 >= b.0 && i <= b.2 + 4 && j + 4 >= b.1 && j <= b.3 + 4 {
                    *b = (grid::min(b.0, i), grid::min(b.1, j), grid::max(b.2, i), grid::max(b.3, j));
                    put = true;
                    break;
                }
            }
            if !put {
                boxes.push((i, j, i, j));
                if boxes.len() > 40 {
                    let all = boxes.iter().fold(boxes[0], |a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
                    boxes = vec![all];
                }
            }
        }
        while boxes.len() > 12 {
            // Too many to look at for every cell: one box around them all.
            let mut all = boxes[0];
            for b in &boxes {
                all = (grid::min(all.0, b.0), grid::min(all.1, b.1), grid::max(all.2, b.2), grid::max(all.3, b.3));
            }
            boxes = vec![all];
        }
        let far = Bound::new(&step, &on_target, via_base, boxes);

        let mut heap = std::mem::replace(&mut self.heap, Queue::new());
        let mut nodes = std::mem::take(&mut self.nodes);
        heap.clear();
        for &s in sources {
            let c = s as usize;
            nodes[c] = Node { cost: 0, from: NONE, seen: ep };
            let (i, j, l) = self.g.ijl(c);
            heap.push(far.at(i, j, l), s);
        }
        let who = net as Owner;
        let allow = &self.maps.allow[k][..];
        let steps = &self.maps.step[k][..];
        let tracks = &self.claims[2 * k * cells..(2 * k + 1) * cells];
        let vias = &self.claims[(2 * k + 1) * cells..(2 * k + 2) * cells];
        let none: [u16; 0] = [];
        let own_tracks = if self.local_on { &self.local[2 * k * cells..(2 * k + 1) * cells] } else { &none[..] };
        let annoyed = self.b.nets[net as usize].soft > 0 || self.b.nets[net as usize].loud > 0;
        // A net whose length matters gives way less: the others then go around it.
        let firm = 100 - self.b.nets[net as usize].short;
        let avoids = !self.hints.avoids.is_empty();
        let squeeze = &self.squeeze[net as usize][..];
        let pres = self.p.pres * firm / 100;
        let walled = |c: usize| -> bool {
            tracks[c] > (if self.local_on { own_tracks[c] } else { 0 })
        };
        let mut found = NONE;
        let mut looked = 0;
        while let Some((f, c32)) = heap.pop() {
            looked += 1;
            if f > self.limit {
                break; // no way within the price allowed
            }
            let c = c32 as usize;
            let l = c / plane_cells;
            let plane = c - l * plane_cells;
            let j = plane / nx;
            let i = plane - j * nx;
            if nodes[c].seen != ep {
                continue; // taken already, at a better price
            }
            nodes[c].seen = ep + 1;
            let here = nodes[c].cost;
            if self.target[c] == ep {
                found = c32;
                if self.limit != u64::MAX {
                    self.limit = self.limit.saturating_sub(here);
                }
                break;
            }
            // Moves on this layer.
            let mut dir = 0;
            while dir < 9 {
                let (di, dj) = (dir % 3, dir / 3); // one more than the step
                let way = dir;
                dir += 1;
                if way == 4 || i + di < wi0 + 1 || j + dj < wj0 + 1 || i + di > wi1 + 1 || j + dj > wj1 + 1 {
                    continue;
                }
                let d = c + dj * nx + di - nx - 1;
                let least = here + step[l][way];
                let old = nodes[d];
                if old.seen | 1 == ep + 1 && old.cost <= least {
                    continue;
                }
                let a = allow[d];
                if a != 0 && a != who {
                    continue;
                }
                // As in `grid::step_key`: each step is stored under one of its two ends.
                let key = match way {
                    5 => c * 4,
                    3 => d * 4,
                    7 => c * 4 + 1,
                    1 => d * 4 + 1,
                    8 => c * 4 + 2,
                    0 => d * 4 + 2,
                    6 => c * 4 + 3,
                    _ => d * 4 + 3,
                };
                let a = steps[key];
                if a != 0 && a != who {
                    continue;
                }
                let diag = way % 2 == 0;
                let mut cong = tracks[d] as u64;
                if self.hard && walled(d) {
                    continue;
                }
                if diag {
                    let e = c + di - 1;
                    let g = c + dj * nx - nx;
                    if self.hard && (walled(e) || walled(g)) {
                        continue;
                    }
                    cong += tracks[e] as u64 + tracks[g] as u64;
                }
                let h = if self.skip_hist { 0 } else { self.hist[d] as u64 * firm / 100 };
                let mut cost = step[l][way] + h;
                if !squeeze.is_empty() {
                    cost += step[l][way] * (squeeze[d] as u64 - 16) / 16;
                }
                if cong != 0 {
                    cost = cost * (100 + pres * cong) / 100;
                }
                if annoyed {
                    cost += self.annoyance(net as usize, d);
                }
                if self.off_lane != 0 {
                    if self.couple[d] == 0 {
                        cost = cost * self.off_lane / 100;
                    }
                } else if self.couple[d] != 0 {
                    cost = cost * self.p.couple_pct / 100;
                }
                cost += self.extra[d] as u64 + self.room[d] as u64 * self.p.room_cost / 100;
                if avoids {
                    cost += self.hints.avoid_cost(net, &self.g, d);
                }
                let next = here + if cost == 0 { 1 } else { cost };
                if old.seen | 1 != ep + 1 || next < old.cost {
                    nodes[d] = Node { cost: next, from: c32, seen: ep };
                    heap.push(next + far.at(i + di - 1, j + dj - 1, l), d as u32);
                }
            }
            // Vias to every other layer.
            let mut useful = false;
            let mut m = 0;
            while m < nl {
                let n = nodes[m * plane_cells + plane];
                if m != l && (n.seen | 1 != ep + 1 || n.cost > here + via_base) {
                    useful = true;
                }
                m += 1;
            }
            if useful && self.via_ok(net, plane) && !(self.hard && self.via_blocked(net, i, j)) {
                let mut cong = 0u64;
                let mut m = 0;
                while m < nl {
                    cong += vias[m * plane_cells + plane] as u64;
                    m += 1;
                }
                let vcost = (via_base + self.hist[c] as u64) * (100 + pres * cong) / 100;
                let mut m = 0;
                while m < nl {
                    let d = m * plane_cells + plane;
                    if m != l && (allow[d] == 0 || allow[d] == who) {
                        let next = here + vcost;
                        if nodes[d].seen | 1 != ep + 1 || next < nodes[d].cost {
                            nodes[d] = Node { cost: next, from: c32, seen: ep };
                            heap.push(next + far.at(i, j, m), d as u32);
                        }
                    }
                    m += 1;
                }
            }
        }
        self.work += looked;
        let mut path = Vec::new();
        let mut c = found;
        while c != NONE {
            path.push(c);
            c = nodes[c as usize].from;
        }
        self.heap = heap;
        self.nodes = nodes;
        if path.is_empty() {
            return None;
        }
        path.reverse();
        Some(path)
    }

    /// `load`, less the claims of the nets in a local negotiation.
    fn outside(&self, net: u32, c: usize) -> u64 {
        let at = 2 * self.class(net) * self.g.cells() + c;
        let l = if self.local_on { self.local[at] } else { 0 };
        (self.claims[at] - l.min(self.claims[at])) as u64
    }

    /// `via_load`, less the claims of the nets in a local negotiation.
    fn outside_via(&self, net: u32, c: usize) -> u64 {
        let at = (2 * self.class(net) + 1) * self.g.cells() + c;
        let l = if self.local_on { self.local[at] } else { 0 };
        (self.claims[at] - l.min(self.claims[at])) as u64
    }

    fn local_add(&mut self, net: usize) {
        for &x in &self.nets[net].claimed {
            self.local[x as usize] = self.local[x as usize].saturating_add(1);
        }
    }

    fn local_remove(&mut self, net: usize) {
        for &x in &self.nets[net].claimed {
            self.local[x as usize] = self.local[x as usize].saturating_sub(1);
        }
    }

    /// PathFinder among a few nets only: every other net's copper is a wall, these share and
    /// negotiate, from a fresh present cost. Returns whether they end clean, all joined.
    pub fn negotiate_local(&mut self, set: &Vec<usize>, iters: u32, pres: u64, cap: Option<u64>) -> bool {
        if self.local.len() != self.claims.len() {
            self.local = vec![0; self.claims.len()];
        }
        let saved_pres = self.p.pres;
        self.p.pres = pres;
        self.hard = true;
        self.local_on = true;
        for &m in set {
            self.local_add(m);
        }
        let mut clean = false;
        let mut broke = false;
        let mut it = 0;
        while it < iters {
            for &m in set {
                if let Some(most) = cap {
                    // What m may cost: all the set may weigh, less what the others weigh now.
                    let mut others = 0;
                    for &o in set {
                        if o != m {
                            others += self.weight(o);
                        }
                    }
                    if others >= most {
                        broke = true;
                        break;
                    }
                    self.budget = most - others;
                }
                let clash = self.clashes(m);
                let open = self.nets[m].status != ROUTED || !self.joins_all(m);
                if clash.is_empty() && !open {
                    continue;
                }
                self.local_remove(m);
                if !open && !self.is_fanout(m) {
                    self.reroute_branches(m, clash);
                } else {
                    self.reroute(m);
                }
                self.local_add(m);
                if cap.is_some() && self.nets[m].status != ROUTED {
                    broke = true;
                    break;
                }
            }
            self.budget = u64::MAX;
            if broke {
                clean = false;
                break;
            }
            clean = true;
            for &m in set {
                let c = self.clashes(m);
                if !c.is_empty() || self.nets[m].status != ROUTED || !self.joins_all(m) {
                    clean = false;
                }
                for &t in &c {
                    self.hist[t as usize] = self.hist[t as usize].saturating_add(self.p.hist_step);
                }
            }
            if clean {
                break;
            }
            // Untangling a clash only makes nets longer: a set already past the cap won't come back.
            if let Some(most) = cap {
                let mut sum = 0;
                for &m in set {
                    sum += self.weight(m);
                }
                if sum >= most {
                    break;
                }
            }
            // With a cap a slow start only wastes time: sets that settle do so at a high price anyway.
            self.p.pres = (self.p.pres * if cap.is_some() { 200 } else { 130 } / 100).min(100_000);
            it += 1;
        }
        self.budget = u64::MAX;
        for &m in set {
            self.local_remove(m);
        }
        self.local_on = false;
        self.p.pres = saved_pres;
        clean
    }

    /// Whether another net's copper claims the spot of a via at (i, j) on any layer.
    pub fn via_blocked(&self, net: u32, i: usize, j: usize) -> bool {
        let mut m = 0;
        while m < self.g.nl {
            let at = self.g.at(i, j, m);
            if self.outside_via(net, at) > 0 || self.outside(net, at) > 0 {
                return true;
            }
            m += 1;
        }
        false
    }



    pub fn window(&self, net: usize, margin: usize) -> (usize, usize, usize, usize) {
        let mut i0 = usize::MAX;
        let mut j0 = usize::MAX;
        let mut i1 = 0;
        let mut j1 = 0;
        for &t in &self.nets[net].terms {
            for &c in &self.access[t].cells {
                let (i, j, _) = self.g.ijl(c as usize);
                i0 = grid::min(i0, i);
                j0 = grid::min(j0, j);
                i1 = grid::max(i1, i);
                j1 = grid::max(j1, j);
            }
        }
        for &(n, c) in &self.hints.waypoints {
            if n as usize == net {
                let (i, j, _) = self.g.ijl(c as usize);
                i0 = grid::min(i0, i);
                j0 = grid::min(j0, j);
                i1 = grid::max(i1, i);
                j1 = grid::max(j1, j);
            }
        }
        if i0 == usize::MAX {
            return (0, 0, self.g.nx - 1, self.g.ny - 1);
        }
        let m = grid::max(margin, grid::max((i1 - i0) / 4, (j1 - j0) / 4));
        (i0.saturating_sub(m), j0.saturating_sub(m), grid::min(i1 + m, self.g.nx - 1), grid::min(j1 + m, self.g.ny - 1))
    }

    /// Connects every pad of a net: a maze-grown Steiner tree. The tree starts at the locked wires or
    /// the first pad, passes the agent's waypoints in order, and then grows to the nearest pad left.
    /// Whether `net` is a poured net routed only by fanning its pads out to its zone's layer.
    pub fn is_fanout(&self, net: usize) -> bool {
        (self.b.class_of(net as u32).pour || self.b.nets[net].pour) && self.b.nets[net].zones != 0
    }

    /// The terminals of a poured net whose pads lie on none of its zone layers.
    pub fn fan_terms(&self, net: usize) -> Vec<usize> {
        let mut out = Vec::new();
        if !self.is_fanout(net) {
            return out;
        }
        let zones = self.b.nets[net].zones;
        for &t in &self.nets[net].terms {
            let mut layers = 0u32;
            for &it in &self.b.terminals[t].items {
                layers |= self.b.fixed[it].layers;
            }
            if layers & zones == 0 {
                out.push(t);
            }
        }
        out
    }

    /// A poured net: from each pad that is off its zone layers, a short track to a via site and a
    /// through via, which reaches the zone. Prefers a via beside the pad to one inside it.
    fn route_fanout(&mut self, net: usize) -> bool {
        let zones = self.b.nets[net].zones;
        let mut zl = 0;
        while zones & (1 << zl) == 0 {
            zl += 1;
        }
        let reach = crate::grid::max(8, (1_500_000 / self.g.pitch) as usize);
        let mut wires = Vec::new();
        let mut missed: Vec<String> = Vec::new();
        for t in self.fan_terms(net) {
            let sources = self.access[t].cells.clone();
            if sources.is_empty() {
                let pad = self.b.fixed[self.b.terminals[t].items[0]];
                missed.push(self.pad_where(&pad));
                continue;
            }
            let (ci, cj, _) = self.g.ijl(sources[0] as usize);
            let i0 = ci.saturating_sub(reach);
            let j0 = cj.saturating_sub(reach);
            let i1 = crate::grid::min(ci + reach, self.g.nx - 1);
            let j1 = crate::grid::min(cj + reach, self.g.ny - 1);
            let mut layers = Vec::new();
            for &c in &sources {
                let (_, _, l) = self.g.ijl(c as usize);
                let mut seen = false;
                for &m in &layers {
                    if m == l {
                        seen = true;
                    }
                }
                if !seen {
                    layers.push(l);
                }
            }
            // Via sites: free of other nets' claims if possible, and outside the pad if possible.
            let mut tiers: Vec<Vec<u32>> = vec![Vec::new(), Vec::new(), Vec::new()];
            let mut j = j0;
            while j <= j1 {
                let mut i = i0;
                while i <= i1 {
                    let plane = j * self.g.nx + i;
                    if self.via_ok(net as u32, plane) {
                        for &l in &layers {
                            let c = self.g.at(i, j, l);
                            if self.usable(net as u32, c) {
                                let mut in_pad = false;
                                for &s0 in &sources {
                                    if s0 as usize == c {
                                        in_pad = true;
                                    }
                                }
                                let mut busy = 0;
                                let mut m = 0;
                                while m < self.g.nl {
                                    busy += self.via_load(net as u32, self.g.at(i, j, m));
                                    m += 1;
                                }
                                let tier = if busy > 0 { 2 } else if in_pad { 1 } else { 0 };
                                tiers[tier].push(c as u32);
                            }
                        }
                    }
                    i += 1;
                }
                j += 1;
            }
            let mut path = None;
            let mut k = 0;
            while k < 3 && path.is_none() {
                if !tiers[k].is_empty() {
                    let targets = tiers[k].clone();
                    path = self.search(net as u32, &sources, &targets, (i0, j0, i1, j1));
                }
                k += 1;
            }
            let mut path = match path {
                Some(p) => p,
                None => {
                    // This pad stays unconnected (reported); the net's other pads still get theirs.
                    let pad = self.b.fixed[self.b.terminals[t].items[0]];
                    missed.push(self.pad_where(&pad));
                    continue;
                }
            };
            let last = path[path.len() - 1] as usize;
            let (i, j, l) = self.g.ijl(last);
            if l != zl {
                path.push(self.g.at(i, j, zl) as u32);
            } else {
                // Already on the zone's layer (a pad there would not need a fan-out): any other layer
                // makes the via.
                path.push(self.g.at(i, j, if zl == 0 { 1 } else { 0 }) as u32);
            }
            self.stamp_own_vias(net, &path);
            wires.push(path);
        }
        self.nets[net].why = if missed.is_empty() {
            String::new()
        } else {
            format!("{} pads have no room for a via to the zone: {}", missed.len(), missed.join(", "))
        };
        let any = !wires.is_empty();
        self.nets[net].wires = wires;
        any
    }

    pub fn route_net(&mut self, net: usize) -> bool {
        self.clear_own();
        if self.is_fanout(net) {
            let ok = self.route_fanout(net);
            self.clear_own();
            return ok;
        }
        for w in self.nets[net].locked.clone() {
            self.stamp_own_vias(net, &w);
        }
        self.roots_tried = 0;
        let ok = self.route_net_inner(net);
        self.clear_own();
        ok
    }

    pub fn clear_own(&mut self) {
        for &p in &self.own_list {
            self.own_drill[p as usize] = 0;
        }
        self.own_list = Vec::new();
    }

    fn take_own(&mut self, plane: usize) {
        if self.own_drill[plane] == 0 {
            self.own_list.push(plane as u32);
        }
        self.own_drill[plane] = self.own_drill[plane].saturating_add(1);
    }

    /// The plane cells of the vias in a wire: where it changes layer.
    pub fn via_planes(&self, wire: &Vec<u32>) -> Vec<usize> {
        let mut out = Vec::new();
        let mut k = 1;
        while k < wire.len() {
            let (i, j, l) = self.g.ijl(wire[k - 1] as usize);
            let (_, _, l2) = self.g.ijl(wire[k] as usize);
            if l != l2 {
                let p = j * self.g.nx + i;
                let mut seen = false;
                for &q in &out {
                    if q == p {
                        seen = true;
                    }
                }
                if !seen {
                    out.push(p);
                }
            }
            k += 1;
        }
        out
    }

    /// Mark the drill room around each via of a wire as taken for the rest of this net.
    fn stamp_own_vias(&mut self, net: usize, wire: &Vec<u32>) {
        let k = self.class(net as u32);
        let offs = self.maps.drill_claim[k].clone();
        for p in self.via_planes(wire) {
            let i = (p % self.g.nx) as i64;
            let j = (p / self.g.nx) as i64;
            for &(di, dj) in &offs {
                let ii = i + di as i64;
                let jj = j + dj as i64;
                if ii >= 0 && jj >= 0 && (ii as usize) < self.g.nx && (jj as usize) < self.g.ny {
                    self.take_own(jj as usize * self.g.nx + ii as usize);
                }
            }
        }
    }

    /// A via of the wire that is too close to an earlier via of the same wire, if any.
    pub fn own_drill_clash(&self, net: usize, wire: &Vec<u32>) -> Option<usize> {
        let c = self.b.class_of(net as u32);
        let need = (c.via_drill + self.b.hole_clearance) as u128;
        let planes = self.via_planes(wire);
        let mut b = 1;
        while b < planes.len() {
            let mut a = 0;
            while a < b {
                let dx = (absdiff(planes[a] % self.g.nx, planes[b] % self.g.nx) as u64 * self.g.pitch) as u128;
                let dy = (absdiff(planes[a] / self.g.nx, planes[b] / self.g.nx) as u64 * self.g.pitch) as u128;
                if dx * dx + dy * dy < need * need {
                    return Some(planes[b]);
                }
                a += 1;
            }
            b += 1;
        }
        None
    }

    fn route_net_inner(&mut self, net: usize) -> bool {
        let terms = self.nets[net].terms.clone();
        if terms.len() < 2 && self.nets[net].locked.is_empty() {
            return true;
        }
        let mut done = vec![false; terms.len()];
        let mut tree: Vec<u32> = Vec::new();
        for w in &self.nets[net].locked {
            for &c in w {
                tree.push(c);
            }
        }
        if tree.is_empty() {
            done = self.roots(net);
            for (k, _) in done.iter().enumerate().filter(|r| *r.1) {
                tree.extend(&self.access[terms[k]].cells);
            }
        }
        self.mark_reached(&terms, &tree, &mut done);
        let mut waypoints = Vec::new();
        for &(n, c) in &self.hints.waypoints {
            if n as usize == net {
                waypoints.push(c);
            }
        }
        let mut wires: Vec<Vec<u32>> = Vec::new();
        // Pads that nothing leads to. The others are joined without them: a net with one lost pad is worth
        // more than no net. Trials that ask for a better whole net get a plain no instead.
        let whole = self.hard || self.near_only || self.budget != u64::MAX || !waypoints.is_empty();
        let mut lost = 0;
        self.limit = self.budget;
        let near = self.window(net, 12);
        let full = (0, 0, self.g.nx - 1, self.g.ny - 1);
        let mut w = 0;
        let mut spread = Spreading::new(self, &terms, &tree);
        let mut skipped = vec![false; terms.len()];
        loop {
            let mut targets = Vec::new();
            if w < waypoints.len() {
                targets.push(waypoints[w]);
            } else {
                let mut k = 0;
                while k < terms.len() {
                    if !done[k] && !skipped[k] {
                        for &c in &self.access[terms[k]].cells {
                            targets.push(c);
                        }
                    }
                    k += 1;
                }
            }
            if targets.is_empty() {
                let mut k = 0;
                while k < terms.len() {
                    if skipped[k] {
                        lost += 1;
                    } else if !done[k] {
                        let pad = self.b.fixed[self.b.terminals[terms[k]].items[0]];
                        self.nets[net].why = format!(
                            "the pad at {} has no usable grid cell (try a finer --pitch, or `lock` a wire to it)",
                            self.pad_where(&pad)
                        );
                        if whole || wires.is_empty() {
                            return false;
                        }
                        lost += 1;
                    }
                    k += 1;
                }
                break;
            }
            // A trial that runs out of time counts as failed: whoever tries puts the old wires back.
            if (self.hard || self.near_only) && self.late() {
                return false;
            }
            if tree.is_empty() && !whole && self.next_root(net) {
                return self.route_net_inner(net);
            }
            if tree.is_empty() {
                self.nets[net].why = String::from("a pad has no usable grid cell");
                return false;
            }
            // A path may put two of its own vias too close together; ban the later one's spot
            // and search again, a few times.
            let mut path = None;
            let mut tries = 0;
            let next = if w < waypoints.len() { None } else { spread.next(&done, &skipped) };
            while tries < 8 {
                // A search of the whole board that must fail is dear. Before a net's first one, a flood shows
                // whether its pads can meet at all.
                let ask = tries == 0 && !whole && self.parts[net] == Parts::Unknown && self.nets[net].locked.is_empty();
                let mut found = self.grow(net, &tree, &targets, next.map(|k| terms[k]), near, (!ask).then_some(full));
                if ask && found.is_none() {
                    self.clear_own();
                    if self.find_parts(net) {
                        return self.route_net_inner(net);
                    }
                    for w in &wires {
                        self.stamp_own_vias(net, w);
                    }
                    found = self.grow(net, &tree, &targets, next.map(|k| terms[k]), full, None);
                }
                match found {
                    Some(p) => match self.own_drill_clash(net, &p) {
                        Some(bad) => {
                            self.take_own(bad);
                            tries += 1;
                        }
                        None => {
                            path = Some(p);
                            break;
                        }
                    },
                    None => break,
                }
            }
            if path.is_none() && !whole && self.parts[net] == Parts::Unknown && self.nets[net].locked.is_empty() {
                self.clear_own();
                if self.find_parts(net) {
                    return self.route_net_inner(net);
                }
                for w in &wires {
                    self.stamp_own_vias(net, w);
                }
            }
            let path = match path {
                Some(p) => p,
                None if !whole && wires.is_empty() && self.nets[net].locked.is_empty() && self.next_root(net) => {
                    self.clear_own();
                    return self.route_net_inner(net);
                }
                None if !whole && next.is_some() => {
                    // Only this pad is out of reach, not the others.
                    if let Some(k) = next {
                        skipped[k] = true;
                    }
                    continue;
                }
                None if !whole && !wires.is_empty() => {
                    lost = done.iter().filter(|d| !**d).count();
                    break;
                }
                None => {
                    self.nets[net].why = if w < waypoints.len() {
                        format!("no path to waypoint {}", w + 1)
                    } else {
                        String::from("no path to the remaining pads")
                    };
                    return false;
                }
            };
            self.stamp_own_vias(net, &path);
            for &c in &path {
                tree.push(c);
            }
            spread.add(self, &path);
            self.mark_reached(&terms, &path, &mut done);
            if path.len() > 1 {
                wires.push(path);
            }
            w += 1;
        }
        self.nets[net].wires = wires;
        if lost > 0 {
            self.nets[net].why = format!("{} of {} pads joined; there is no way to the rest", terms.len() - lost, terms.len());
        }
        true
    }

    /// The pads that a net's trees grow from: its first one, or the first of each part.
    fn roots(&self, net: usize) -> Vec<bool> {
        let terms = &self.nets[net].terms;
        let split = matches!(self.parts[net], Parts::Pocket | Parts::Boards);
        let mut seen: Vec<u32> = Vec::new();
        (0..terms.len()).map(|k| {
            let part = if split { self.part[terms[k]] } else { 0 };
            let root = if part == 0 { k == 0 && !split } else { !seen.contains(&part) };
            seen.push(part);
            root
        }).collect()
    }

    /// Finds which pads of a net a track could join if no other net were there: floods from each pad over the
    /// cells, steps and vias that fixed copper and the edge allow. True if that takes more than one flood.
    fn find_parts(&mut self, net: usize) -> bool {
        let n = net as u32;
        let (nx, nl) = (self.g.nx, self.g.nl);
        let plane = nx * self.g.ny;
        let mut seen = vec![false; self.g.cells()];
        let terms = self.nets[net].terms.clone();
        let mut count = 0;
        let mut boards = true;
        for &t in &terms {
            self.part[t] = 0;
        }
        for &t in &terms {
            let cells = &self.access[t].cells;
            if self.part[t] != 0 || cells.is_empty() {
                boards = boards && !cells.is_empty();
                continue;
            }
            count += 1;
            let mut queue: Vec<u32> = cells.iter().copied().filter(|c| !std::mem::replace(&mut seen[*c as usize], true)).collect();
            let mut size = queue.len();
            while let Some(c) = queue.pop() {
                let c = c as usize;
                let (at, l) = (c % plane, c / plane);
                let mut go = |d: usize| {
                    if !seen[d] && self.usable(n, d) {
                        seen[d] = true;
                        size += 1;
                        queue.push(d as u32);
                    }
                };
                for d in (0..9).filter(|d| *d != 4) {
                    let (di, dj) = (d as i64 % 3 - 1, d as i64 / 3 - 1);
                    if self.step_ok(n, c, di, dj) {
                        go((c as i64 + dj * nx as i64 + di) as usize);
                    }
                }
                if self.via_ok(n, at) {
                    for m in (0..nl).filter(|m| *m != l) {
                        go(m * plane + at);
                    }
                }
            }
            boards = boards && size > self.g.cells() / 100;
            for &u in &terms {
                if self.part[u] == 0 && self.access[u].cells.iter().any(|c| seen[*c as usize]) {
                    self.part[u] = count;
                }
            }
        }
        self.parts[net] = if count < 2 { Parts::One } else if boards { Parts::Boards } else { Parts::Pocket };
        count > 1
    }

    /// How many parts fixed copper and the edge cut a net's pads into, looked at anew.
    pub fn count_parts(&mut self, net: usize) -> u32 {
        self.find_parts(net);
        self.nets[net].terms.iter().map(|t| self.part[*t]).max().unwrap_or(0)
    }

    /// The nets in parts that might get through on a narrower track.
    pub fn squeezed(&self) -> Vec<usize> {
        (1..self.nets.len()).filter(|n| matches!(self.parts[*n], Parts::Pocket | Parts::Boards) && !self.b.narrowed(*n)).collect()
    }

    /// The next wire of a net, from its tree to a pad: the nearest of `targets`, or from pad `one` back to the
    /// tree if it is given.
    fn grow(&mut self, net: usize, tree: &Vec<u32>, targets: &Vec<u32>, one: Option<usize>, near: (usize, usize, usize, usize), full: Option<(usize, usize, usize, usize)>) -> Option<Vec<u32>> {
        let from = one.map(|t| self.access[t].cells.clone());
        let (from, to) = match &from {
            Some(cells) => (cells, tree),
            None => (tree, targets),
        };
        let mut path = self.search(net as u32, from, to, near);
        if let (None, false, Some(full)) = (&path, self.near_only, full) {
            path = self.search(net as u32, from, to, full);
        }
        if let (Some(p), true) = (&mut path, one.is_some()) {
            p.reverse();
        }
        path
    }

    /// Makes the next pad the one that the net grows from, if the present one leads nowhere. False once
    /// every pad has had its turn.
    fn next_root(&mut self, net: usize) -> bool {
        self.roots_tried += 1;
        if self.roots_tried >= self.nets[net].terms.len().min(6) {
            self.nets[net].terms.rotate_right(self.roots_tried - 1);
            return false;
        }
        self.nets[net].terms.rotate_left(1);
        true
    }

    pub fn pad_where(&self, pad: &Item) -> String {
        format!(
            "({}, {}) mm",
            crate::text::mm(pad.x as i64 + self.b.origin.0),
            crate::text::mm(pad.y as i64 + self.b.origin.1)
        )
    }

    fn mark_reached(&self, terms: &Vec<usize>, cells: &Vec<u32>, done: &mut Vec<bool>) {
        let mut k = 0;
        while k < terms.len() {
            if !done[k] {
                'find: for &a in &self.access[terms[k]].cells {
                    for &c in cells {
                        if a == c {
                            done[k] = true;
                            break 'find;
                        }
                    }
                }
            }
            k += 1;
        }
    }

    /// The order in which to route: priority first, then differential pairs (partner before
    /// follower), then short nets first. A seed shuffles nets of equal rank, for candidates.
    pub fn order(&self) -> Vec<usize> {
        let mut rng = Rng::new(self.p.seed);
        let mut keyed: Vec<(u64, usize)> = Vec::new();
        let mut n = 1;
        while n < self.nets.len() {
            let (i0, j0, i1, j1) = self.window(n, 0);
            let span = ((i1 - i0) + (j1 - j0)) as u64;
            let prio = self.b.class_of(n as u32).priority as u64 + self.hints.boost(n as u32);
            let jitter = if self.p.seed == 1 { 0 } else { rng.below(span / 2 + 3) };
            let rank = (1000 - prio.min(999)) * 1_000_000_000 + (span + jitter) * 10;
            keyed.push((rank, n));
            n += 1;
        }
        // Sort on the whole pair: ties in rank then go by net number, so every sort gives one order.
        keyed.sort_unstable();
        // Plane fan-outs first: escape vias next to their pads, as a person places them, before
        // the signals take the room.
        let mut fans = Vec::new();
        let mut rest = Vec::new();
        for &e in &keyed {
            if self.is_fanout(e.1) {
                fans.push(e);
            } else {
                rest.push(e);
            }
        }
        keyed = fans;
        keyed.append(&mut rest);
        let mut out = Vec::new();
        let mut placed = vec![false; self.nets.len()];
        for &(_, n) in &keyed {
            if placed[n] {
                continue;
            }
            let pair = self.b.nets[n].pair as usize;
            if pair != 0 && self.b.nets[n].follower && !placed[pair] {
                out.push(pair);
                placed[pair] = true;
            }
            out.push(n);
            placed[n] = true;
            if pair != 0 && !self.b.nets[n].follower && !placed[pair] {
                out.push(pair);
                placed[pair] = true;
            }
        }
        out
    }

    /// Before a follower of a pair is routed, the cells just outside its partner's claim get cheaper.
    fn mark_couple(&mut self, net: usize, on: bool) {
        let pair = self.b.nets[net].pair as usize;
        if pair == 0 || !self.b.nets[net].follower || self.nets[pair].claimed.is_empty() {
            return;
        }
        let cells = self.g.cells();
        let vt = 2 * self.class(net as u32);
        let mut claimed = Vec::new();
        for &x in &self.nets[pair].claimed {
            if x as usize / cells == vt {
                claimed.push((x as usize % cells) as u32);
            }
        }
        if !on {
            for &c in &claimed {
                let (i, j, l) = self.g.ijl(c as usize);
                self.clear_ring(i, j, l);
            }
            return;
        }
        // Use `stamp` of the partner's last claim: those cells have the partner's epoch only if no
        // other net was claimed since, so recompute a fresh mark set instead.
        self.search_epoch = self.search_epoch.wrapping_add(2);
        let ep = self.search_epoch;
        for &c in &claimed {
            self.nodes[c as usize].seen = ep;
        }
        for &c in &claimed {
            let (i, j, l) = self.g.ijl(c as usize);
            let mut dj = -1i64;
            while dj <= 1 {
                let mut di = -1i64;
                while di <= 1 {
                    let ii = i as i64 + di;
                    let jj = j as i64 + dj;
                    if ii >= 0 && jj >= 0 && (ii as usize) < self.g.nx && (jj as usize) < self.g.ny {
                        let at = self.g.at(ii as usize, jj as usize, l);
                        if self.nodes[at].seen != ep {
                            self.couple[at] = 1;
                        }
                    }
                    di += 1;
                }
                dj += 1;
            }
        }
    }

    fn clear_ring(&mut self, i: usize, j: usize, l: usize) {
        let mut dj = -1i64;
        while dj <= 1 {
            let mut di = -1i64;
            while di <= 1 {
                let ii = i as i64 + di;
                let jj = j as i64 + dj;
                if ii >= 0 && jj >= 0 && (ii as usize) < self.g.nx && (jj as usize) < self.g.ny {
                    let at = self.g.at(ii as usize, jj as usize, l);
                    self.couple[at] = 0;
                }
                di += 1;
            }
            dj += 1;
        }
    }

    pub fn routable(&self, net: usize) -> bool {
        let s = self.nets[net].status;
        // A fanned-out pour is placed once, before the signals, and then stays.
        let placed = self.is_fanout(net) && s == ROUTED;
        s != SKIPPED && s != SINGLE && s != BLOCKED && !placed && !self.hints.skipped(net as u32)
    }

    /// Routes one net from scratch, ignoring nothing but its locked wires.
    pub fn reroute(&mut self, net: usize) {
        self.rip(net);
        self.remove_claims(net);
        self.mark_couple(net, true);
        let ok = self.route_net(net);
        self.mark_couple(net, false);
        if ok {
            self.nets[net].status = ROUTED;
            if self.joins_all(net) {
                self.nets[net].why = String::new();
            }
        } else {
            self.nets[net].wires = Vec::new();
            self.nets[net].status = FAILED;
        }
        self.add_claims(net);
    }

    /// Reroutes only the wires of a net that touch its clashing cells, with any wire that grew from
    /// them, then joins the pads left out to the rest of its tree. Falls back to a whole reroute
    /// if the pads can't all be joined that way.
    pub fn reroute_branches(&mut self, net: usize, mut clash: Vec<u32>) {
        clash.sort_unstable();
        let count = self.nets[net].wires.len();
        let mut gone = vec![false; count];
        let mut k = 0;
        while k < count {
            let mut cells = Vec::new();
            self.wire_touched(&self.nets[net].wires[k], &mut cells);
            for &c in &cells {
                if has(&clash, c) {
                    gone[k] = true;
                    break;
                }
            }
            k += 1;
        }
        let keep = self.still_joined(net, &gone);
        self.remove_claims(net);
        let old = std::mem::take(&mut self.nets[net].wires);
        let mut k = 0;
        while k < old.len() {
            if keep[k] {
                self.nets[net].wires.push(old[k].clone());
            }
            k += 1;
        }
        self.mark_couple(net, true);
        self.extend_net(net);
        self.mark_couple(net, false);
        if self.joins_all(net) {
            self.add_claims(net);
        } else if self.near_only {
            // A `shake` move: over budget or boxed in, so the move is off.
            self.nets[net].status = FAILED;
            self.add_claims(net);
        } else {
            self.reroute(net);
        }
    }

    /// Whether a net can be routed at all with the board empty of other routed nets: decides
    /// between `failed` (crowded out) and `blocked` (cut off by fixed copper).
    pub fn check_blocked(&mut self, net: usize) {
        let saved_pres = self.p.pres;
        // A huge present cost is still finite: blocked means no path even through other nets.
        self.p.pres = 0;
        let wires = std::mem::take(&mut self.nets[net].wires);
        let ok = self.route_net(net);
        self.nets[net].wires = wires;
        self.p.pres = saved_pres;
        if !ok {
            self.nets[net].status = BLOCKED;
        }
    }

    /// Whether the time for the present stage is up. Never without `--time`.
    pub fn late(&self) -> bool {
        self.until.is_some_and(|t| std::time::Instant::now() >= t)
    }

    /// One PathFinder iteration: reroute the nets that clash (all of them on the first pass), then
    /// raise history on the cells still shared and the price of sharing. Returns the clashing nets.
    pub fn iterate(&mut self, order: &Vec<usize>) -> Vec<usize> {
        let first = self.iter == 0;
        for &n in order {
            if !self.routable(n) || !first && self.late() {
                continue;
            }
            let clash = if first { Vec::new() } else { self.clashes(n) };
            let redo = first || self.nets[n].status == OPEN || self.nets[n].status == FAILED || !clash.is_empty();
            if redo && self.p.incremental != 0 && !first && self.nets[n].status == ROUTED && !clash.is_empty() && !self.is_fanout(n) {
                self.reroute_branches(n, clash);
            } else if redo {
                self.reroute(n);
                if self.nets[n].status == FAILED && self.nets[n].wires.is_empty() {
                    self.check_blocked(n);
                }
            }
        }
        let mut bad = Vec::new();
        for &n in order {
            let c = self.clashes(n);
            if !c.is_empty() {
                for &t in &c {
                    self.hist[t as usize] = self.hist[t as usize].saturating_add(self.p.hist_step);
                }
                bad.push(n);
            }
        }
        self.iter += 1;
        self.p.pres = (self.p.pres * self.p.pres_growth / 100).min(100_000);
        if bad.len() < self.best {
            self.best = bad.len();
            self.since_best = 0;
        } else {
            self.since_best += 1;
        }
        bad
    }

    /// Every net's wires, status and reason, to go back to later.
    pub fn snapshot(&self) -> Vec<(Vec<Vec<u32>>, u8, String)> {
        let mut out = Vec::new();
        for n in &self.nets {
            out.push((n.wires.clone(), n.status, n.why.clone()));
        }
        out
    }

    /// Puts back what `snapshot` took, claims included.
    pub fn restore(&mut self, snap: Vec<(Vec<Vec<u32>>, u8, String)>) {
        let mut n = 0;
        while n < self.nets.len() {
            self.remove_claims(n);
            n += 1;
        }
        let mut n = 0;
        for (wires, status, why) in snap {
            self.nets[n].wires = wires;
            self.nets[n].status = status;
            self.nets[n].why = why;
            if !self.nets[n].wires.is_empty() || !self.nets[n].locked.is_empty() {
                self.add_claims(n);
            }
            n += 1;
        }
    }

    /// Which wires of `net` stay joined to its root (its locked wires, or else its first pad)
    /// once the wires marked in `gone` are taken away. A wire joins where it shares a cell with
    /// the tree, as in `route_net_inner`, so a wire that grew from a gone one goes with it.
    fn still_joined(&self, net: usize, gone: &Vec<bool>) -> Vec<bool> {
        let wires = &self.nets[net].wires;
        let mut tree: Vec<u32> = Vec::new();
        for w in &self.nets[net].locked {
            for &c in w {
                tree.push(c);
            }
        }
        if tree.is_empty() {
            for (k, _) in self.roots(net).iter().enumerate().filter(|r| *r.1) {
                tree.extend(&self.access[self.nets[net].terms[k]].cells);
            }
        }
        // Which wires pass through a cell, sorted by cell. From the root's cells on, a wire that shares one is
        // joined, and brings its own.
        let mut at: Vec<(u32, u32)> = Vec::new();
        for (k, w) in wires.iter().enumerate().filter(|w| !gone[w.0]) {
            at.extend(w.iter().map(|c| (*c, k as u32)));
        }
        at.sort_unstable();
        let mut keep = vec![false; wires.len()];
        while let Some(c) = tree.pop() {
            let from = at.partition_point(|x| x.0 < c);
            for x in at[from..].iter().take_while(|x| x.0 == c) {
                let k = x.1 as usize;
                if !std::mem::replace(&mut keep[k], true) {
                    tree.extend(&wires[k]);
                }
            }
        }
        keep
    }

    /// How many of the net's pads the kept wires (and its locked ones) reach. The first pad
    /// counts as reached when there is no locked wire, being the root.
    fn pads_reached(&self, net: usize, keep: &Vec<bool>) -> usize {
        let mut cells: Vec<u32> = Vec::new();
        for w in &self.nets[net].locked {
            for &c in w {
                cells.push(c);
            }
        }
        let mut roots = vec![false; self.nets[net].terms.len()];
        if cells.is_empty() {
            // The root pad's cells are part of the tree: a pad sharing a cell with it is joined
            // with no wire, as `route_net_inner` counts it.
            roots = self.roots(net);
            for (k, _) in roots.iter().enumerate().filter(|r| *r.1) {
                cells.extend(&self.access[self.nets[net].terms[k]].cells);
            }
        }
        let mut k = 0;
        while k < self.nets[net].wires.len() {
            if keep[k] {
                for &c in &self.nets[net].wires[k] {
                    cells.push(c);
                }
            }
            k += 1;
        }
        cells.sort_unstable();
        let terms = &self.nets[net].terms;
        let mut count = 0;
        let mut t = 0;
        while t < terms.len() {
            let mut reached = roots[t];
            for &a in &self.access[terms[t]].cells {
                if !reached && has(&cells, a) {
                    reached = true;
                }
            }
            if reached {
                count += 1;
            }
            t += 1;
        }
        count
    }

    /// Whether the net's wires reach every one of its pads (a cut net doesn't), within each part if it is in parts.
    pub fn joins_all(&self, net: usize) -> bool {
        let keep = vec![true; self.nets[net].wires.len()];
        self.pads_reached(net, &keep) == self.nets[net].terms.len()
    }

    /// Joins what it can of a net's missing pads to the copper it already has, through room that
    /// no other net claims. Run with `hard` set and the net's own claims removed. Keeps whatever
    /// it joins, even when some pad stays out of reach.
    pub fn extend_net(&mut self, net: usize) {
        let terms = self.nets[net].terms.clone();
        if terms.is_empty() {
            return;
        }
        let mut tree: Vec<u32> = Vec::new();
        for w in &self.nets[net].locked {
            for &c in w {
                tree.push(c);
            }
        }
        let mut done = vec![false; terms.len()];
        if tree.is_empty() {
            done = self.roots(net);
            for (k, _) in done.iter().enumerate().filter(|r| *r.1) {
                tree.extend(&self.access[terms[k]].cells);
            }
        }
        for w in &self.nets[net].wires {
            for &c in w {
                tree.push(c);
            }
        }
        if tree.is_empty() {
            return;
        }
        self.mark_reached(&terms, &tree, &mut done);
        self.clear_own();
        for w in self.nets[net].locked.clone() {
            self.stamp_own_vias(net, &w);
        }
        for w in self.nets[net].wires.clone() {
            self.stamp_own_vias(net, &w);
        }
        self.limit = self.budget;
        if self.budget != u64::MAX {
            // The wires that stay have spent their part of it.
            self.limit = self.budget.saturating_sub(self.weight(net));
        }
        let near = self.window(net, 12);
        let full = (0, 0, self.g.nx - 1, self.g.ny - 1);
        let mut spread = Spreading::new(self, &terms, &tree);
        let mut skipped = vec![false; terms.len()];
        loop {
            let mut targets = Vec::new();
            let mut k = 0;
            while k < terms.len() {
                if !done[k] && !skipped[k] {
                    for &c in &self.access[terms[k]].cells {
                        targets.push(c);
                    }
                }
                k += 1;
            }
            if targets.is_empty() {
                break;
            }
            let mut path = None;
            let mut tries = 0;
            let next = spread.next(&done, &skipped);
            while tries < 8 {
                let found = self.grow(net, &tree, &targets, next.map(|k| terms[k]), near, Some(full));
                match found {
                    Some(p) => match self.own_drill_clash(net, &p) {
                        Some(bad) => {
                            self.take_own(bad);
                            tries += 1;
                        }
                        None => {
                            path = Some(p);
                            break;
                        }
                    },
                    None => break,
                }
            }
            let path = match path {
                Some(p) => p,
                None => match next {
                    Some(k) if !self.near_only => {
                        skipped[k] = true;
                        continue;
                    }
                    _ => break,
                },
            };
            self.stamp_own_vias(net, &path);
            for &c in &path {
                tree.push(c);
            }
            spread.add(self, &path);
            self.mark_reached(&terms, &path, &mut done);
            if path.len() > 1 {
                self.nets[net].wires.push(path);
            }
        }
        self.clear_own();
    }

    /// After legalisation: each net that was dropped or cut tries again to join its missing pads,
    /// now only through free room, so nothing it adds can clash. Returns a report line per net
    /// that gained pads.
    pub fn repair(&mut self, order: &Vec<usize>) -> Vec<String> {
        let mut report = Vec::new();
        self.hard = true;
        for &n in order {
            if !self.wants_repair(n) || self.late() {
                continue;
            }
            let all = vec![true; self.nets[n].wires.len()];
            let before = self.pads_reached(n, &all);
            let old = self.nets[n].wires.clone();
            self.remove_claims(n);
            self.extend_net(n);
            self.add_claims(n);
            if !self.clashes(n).is_empty() {
                // Cannot happen with `hard` set; keep the old copper if it does.
                self.remove_claims(n);
                self.nets[n].wires = old;
                self.add_claims(n);
                continue;
            }
            let all = vec![true; self.nets[n].wires.len()];
            let after = self.pads_reached(n, &all);
            let total = self.nets[n].terms.len();
            if after <= before {
                if self.nets[n].wires.len() != old.len() {
                    self.remove_claims(n);
                    self.nets[n].wires = old;
                    self.add_claims(n);
                }
                continue;
            }
            self.nets[n].status = ROUTED;
            let name = self.b.nets[n].name.clone();
            if after == total {
                self.nets[n].why = String::new();
                report.push(format!("repaired {}: joined all {} pads through free room", name, total));
            } else {
                self.nets[n].why = format!("{} of {} pads joined; no free room was left for the rest", after, total);
                report.push(format!("repaired {}: now {} of {} pads, was {}", name, after, total, before));
            }
        }
        self.hard = false;
        report
    }

    /// Via trimming: each complete net, other nets standing as walls, is routed again with vias
    /// `factor` times dearer. The new copper stays only if it joins every pad, clashes with
    /// nothing, has fewer vias, and is at most twice as long plus 10 mm. A net that moved frees
    /// room, so the pass runs until a round saves nothing, at most `rounds` times. Fan-outs (their
    /// vias reach the plane), pair members, length-matched nets and nets with waypoints are left
    /// alone.
    pub fn trim_vias(&mut self, order: &Vec<usize>, factor: u64, rounds: u32) -> Vec<String> {
        let mut report = Vec::new();
        if factor == 0 {
            return report;
        }
        let old_cost = self.p.via_cost;
        let old_wrong = self.p.wrong_dir;
        self.p.via_cost = old_cost.saturating_mul(factor);
        self.p.wrong_dir = self.p.trim_wrong;
        self.skip_hist = self.p.trim_hist == 0;
        self.hard = true;
        let mut saved = 0usize;
        let mut moved = 0usize;
        let mut round = 0;
        while round < rounds {
            round += 1;
            let mut this_round = 0usize;
            for &n in order {
                if !self.may_trim(n) || self.late() {
                    continue;
                }
                let before = self.vias(n).len();
                if before == 0 {
                    continue;
                }
                let len0 = self.length(n).total;
                let old = self.nets[n].wires.clone();
                let why = self.nets[n].why.clone();
                self.rip(n);
                self.remove_claims(n);
                let ok = self.route_net(n);
                self.add_claims(n);
                let good = ok
                    && self.joins_all(n)
                    && self.clashes(n).is_empty()
                    && self.vias(n).len() < before
                    && self.length(n).total <= 2 * len0 + 10_000_000;
                if good {
                    this_round += before - self.vias(n).len();
                    moved += 1;
                } else {
                    self.remove_claims(n);
                    self.nets[n].wires = old;
                    self.add_claims(n);
                }
                self.nets[n].status = ROUTED;
                self.nets[n].why = why;
            }
            saved += this_round;
            if this_round == 0 {
                break;
            }
        }
        self.hard = false;
        self.skip_hist = false;
        self.p.via_cost = old_cost;
        self.p.wrong_dir = old_wrong;
        if saved > 0 {
            report.push(format!("trimmed {} vias by routing {} nets again with dearer vias", saved, moved));
        }
        report
    }

    /// Takes away copper that leads nowhere, left when a branch was rerouted: whole wires that no
    /// pad needs, and the loose ends of the others.
    pub fn prune(&mut self, order: &Vec<usize>) -> Vec<String> {
        let mut before = 0;
        let mut after = 0;
        for &n in order {
            if self.nets[n].status != ROUTED || self.is_fanout(n) || self.nets[n].wires.is_empty() {
                continue;
            }
            before += self.vias(n).len();
            self.remove_claims(n);
            let all = vec![true; self.nets[n].wires.len()];
            let whole = self.pads_reached(n, &all);
            let joined = self.joins_all(n);
            loop {
                let old = self.nets[n].wires.clone();
                let mut gone = vec![false; old.len()];
                let mut k = old.len();
                while k > 0 {
                    k -= 1;
                    gone[k] = true;
                    let keep = self.still_joined(n, &gone);
                    if self.pads_reached(n, &keep) < whole {
                        gone[k] = false;
                    }
                }
                let keep = self.still_joined(n, &gone);
                self.nets[n].wires = Vec::new();
                let mut cut = 0;
                let mut k = 0;
                while k < old.len() {
                    if keep[k] {
                        self.nets[n].wires.push(old[k].clone());
                    } else {
                        cut += 1;
                    }
                    k += 1;
                }
                cut += self.trim_ends(n);
                // Never at the cost of a pad.
                let none = vec![false; self.nets[n].wires.len()];
                let left = self.still_joined(n, &none);
                if self.pads_reached(n, &left) < whole || self.joins_all(n) != joined {
                    self.nets[n].wires = old;
                    break;
                }
                if cut == 0 {
                    break;
                }
            }
            self.add_claims(n);
            after += self.vias(n).len();
        }
        if after < before {
            vec![format!("pruned {} vias on tracks that led nowhere", before - after)]
        } else {
            Vec::new()
        }
    }

    /// Shortens each wire whose end is on no pad and on no other copper of the net.
    fn trim_ends(&mut self, net: usize) -> usize {
        let mut held: Vec<u32> = Vec::new();
        for &t in &self.nets[net].terms {
            for &c in &self.access[t].cells {
                held.push(c);
            }
        }
        for w in &self.nets[net].locked {
            for &c in w {
                held.push(c);
            }
        }
        let mut cut = 0;
        let mut k = 0;
        while k < self.nets[net].wires.len() {
            let w = self.nets[net].wires[k].clone();
            let on = |c: u32| -> bool {
                held.iter().any(|&h| h == c) || {
                    let mut m = 0;
                    let mut hit = false;
                    while m < self.nets[net].wires.len() {
                        if m != k && self.nets[net].wires[m].iter().any(|&d| d == c) {
                            hit = true;
                        }
                        m += 1;
                    }
                    hit
                }
            };
            let mut a = 0;
            let mut z = w.len();
            while z > a + 1 && !on(w[z - 1]) {
                z -= 1;
            }
            while a + 1 < z && !on(w[a]) {
                a += 1;
            }
            if a > 0 || z < w.len() {
                cut += 1;
                self.nets[net].wires[k] = w[a..z].to_vec();
            }
            k += 1;
        }
        self.nets[net].wires.retain(|w| w.len() > 1);
        cut
    }

    /// What `shake` lowers: the price of a net's copper as the search counts it, congestion
    /// aside. That is its steps, by layer and direction, plus its vias.
    pub fn weight(&self, net: usize) -> u64 {
        let k = self.class(net as u32);
        let mut step = Vec::new();
        let mut l = 0;
        while l < self.g.nl {
            let mut d = 0;
            while d < 9 {
                step.push(if d == 4 { 0 } else { self.step_base(net as u32, k, l, d as i64 % 3 - 1, d as i64 / 3 - 1) });
                d += 1;
            }
            l += 1;
        }
        let annoyed = self.b.nets[net].soft > 0 || self.b.nets[net].loud > 0;
        let mut sum = 0;
        for w in &self.nets[net].wires {
            let mut n = 0;
            while n + 1 < w.len() {
                let (i, j, l) = self.g.ijl(w[n] as usize);
                let (i2, j2, l2) = self.g.ijl(w[n + 1] as usize);
                if l == l2 {
                    let mut one = step[l * 9 + (j2 + 1 - j) * 3 + (i2 + 1 - i)];
                    if !self.squeeze[net].is_empty() {
                        one = one * self.squeeze[net][w[n + 1] as usize] as u64 / 16;
                    }
                    sum += one;
                    sum += self.room[w[n + 1] as usize] as u64 * self.p.room_cost / 100;
                    if annoyed {
                        sum += self.annoyance(net, w[n + 1] as usize);
                    }
                } else {
                    sum += self.p.via_cost * self.hints.via_pct(net as u32) / 100;
                }
                n += 1;
            }
        }
        sum
    }

    /// Group moves that save vias, once the board is routed. `trim_vias` moves one net among
    /// walls; here a net (or one branch of it) may push through its neighbours at a price, and
    /// it and the few nets it ran into then negotiate among themselves, every other net a wall.
    /// The move stays only if all of them are whole and clean, with no more vias than before
    /// and less total weight (length, plus each via at its price); otherwise it is undone. So
    /// the board stays complete throughout. Rounds differ in the price of pushing through. In the first two
    /// thirds of them the neighbours just go around the moved net (`make_way`), which finds most of the
    /// gain in a fifth of the time; only the last ones negotiate.
    pub fn shake(&mut self, order: &Vec<usize>, factor: u64, rounds: u32, max_victims: usize) -> Vec<String> {
        const PUSH: [u64; 4] = [400, 150, 1000, 60];
        let mut report = Vec::new();
        if factor == 0 || rounds == 0 {
            return report;
        }
        let saved_params = (self.p.via_cost, self.p.wrong_dir);
        self.p.via_cost = saved_params.0.saturating_mul(factor);
        self.p.wrong_dir = self.p.trim_wrong;
        // The board's history says where the whole board was crowded; these moves are local.
        let cells = self.hist.len();
        let history = std::mem::replace(&mut self.hist, vec![0; cells]);
        let mut tries = 0usize;
        let mut kept = 0usize;
        let mut before = 0usize;
        for &n in order {
            before += self.vias(n).len();
        }
        self.near_only = true;
        let mut idle = 0;
        let mut round = 0;
        let end = self.work.saturating_add(self.p.shake_work.saturating_mul(1_000_000));
        while round < rounds && idle < PUSH.len() && self.work < end {
            let push = PUSH[round as usize % PUSH.len()];
            round += 1;
            let quick = round * 3 <= rounds * 2;
            let mut gained = false;
            for &n in order {
                if !self.may_trim(n) || self.vias(n).is_empty() || self.work >= end || self.late() {
                    continue;
                }
                tries += 1;
                if self.shake_one(n, None, push, max_victims, quick) {
                    kept += 1;
                    gained = true;
                }
                if self.nets[n].terms.len() < 3 {
                    continue;
                }
                // One branch at a time: the wire that holds each via.
                let mut seeds = Vec::new();
                for w in &self.nets[n].wires {
                    let mut k = 0;
                    while k + 1 < w.len() {
                        if self.g.ijl(w[k] as usize).2 != self.g.ijl(w[k + 1] as usize).2 {
                            seeds.push(w[k]);
                            break;
                        }
                        k += 1;
                    }
                }
                for s in seeds {
                    if self.work >= end {
                        break;
                    }
                    tries += 1;
                    if self.shake_one(n, Some(s), push, max_victims, quick) {
                        kept += 1;
                        gained = true;
                    }
                }
            }
            idle = if gained { 0 } else { idle + 1 };
        }
        self.near_only = false;
        self.hist = history;
        self.p.via_cost = saved_params.0;
        self.p.wrong_dir = saved_params.1;
        let mut after = 0usize;
        for &n in order {
            after += self.vias(n).len();
        }
        if kept > 0 {
            report.push(format!("shook {} vias down to {}: kept {} of {} group moves in {} rounds", before, after, kept, tries, round));
        }
        if self.work >= end {
            report.push(String::from("stopped shaking for lack of time; `--set shake_work=N` allows more (N million cells)"));
        }
        report
    }

    /// One `shake` move: all of net `n`, or only the branches through cell `seed`.
    fn shake_one(&mut self, n: usize, seed: Option<u32>, push: u64, max_victims: usize, quick: bool) -> bool {
        let mut saved: Vec<(usize, Vec<Vec<u32>>, u8, String)> = Vec::new();
        saved.push((n, self.nets[n].wires.clone(), self.nets[n].status, self.nets[n].why.clone()));
        let own = self.weight(n);
        let mut weight = own;
        let mut vias = self.vias(n).len();
        let pres = self.p.pres;
        self.p.pres = push;
        self.hard = false;
        self.budget = own;
        match seed {
            Some(c) => self.reroute_branches(n, vec![c]),
            None => self.reroute(n),
        }
        self.p.pres = pres;
        self.budget = u64::MAX;
        // Its neighbours can only lose by making way, so the net itself must gain.
        let mut good = self.nets[n].status == ROUTED && self.joins_all(n) && self.weight(n) < own;
        if good && !self.clashes(n).is_empty() {
            let mut set = Vec::new();
            let mut m = 1;
            while m < self.nets.len() && good {
                if m != n && !self.nets[m].claimed.is_empty() && !self.clashes(m).is_empty() {
                    if set.len() >= max_victims || !self.may_trim(m) || !self.nets[m].locked.is_empty() {
                        good = false;
                    } else {
                        weight += self.weight(m);
                        vias += self.vias(m).len();
                        saved.push((m, self.nets[m].wires.clone(), self.nets[m].status, self.nets[m].why.clone()));
                        set.push(m);
                    }
                }
                m += 1;
            }
            if good {
                if quick {
                    good = self.make_way(&set, n, weight);
                } else {
                    set.push(n);
                    good = self.negotiate_local(&set, 30, 100, Some(weight));
                }
                self.hard = false;
                let mut c = 0;
                while c < self.hist.len() {
                    self.hist[c] = 0;
                    c += 1;
                }
            }
        }
        if good {
            let mut now = 0;
            let mut now_vias = 0;
            for e in &saved {
                now += self.weight(e.0);
                now_vias += self.vias(e.0).len();
            }
            good = now < weight && now_vias <= vias;
        }
        if !good {
            for e in &saved {
                self.remove_claims(e.0);
            }
            for e in saved {
                let m = e.0;
                self.nets[m].wires = e.1;
                self.nets[m].status = e.2;
                self.nets[m].why = e.3;
                if !self.nets[m].wires.is_empty() || !self.nets[m].locked.is_empty() {
                    self.add_claims(m);
                }
            }
        }
        good
    }

    /// The quick form of a local negotiation: net `n` stays where it is, and each net that it ran into goes
    /// around it, all other copper a wall, for no more than what is left of `most`.
    fn make_way(&mut self, set: &Vec<usize>, n: usize, most: u64) -> bool {
        self.hard = true;
        let mut good = true;
        let mut sum = self.weight(n) + set.iter().map(|m| self.weight(*m)).sum::<u64>();
        for &m in set {
            let others = sum - self.weight(m);
            if others >= most {
                good = false;
                break;
            }
            self.budget = most - others;
            let clash = self.clashes(m);
            if !clash.is_empty() {
                self.reroute_branches(m, clash);
            }
            if self.nets[m].status != ROUTED || !self.joins_all(m) || !self.clashes(m).is_empty() {
                good = false;
                break;
            }
            sum = others + self.weight(m);
        }
        self.budget = u64::MAX;
        self.hard = false;
        good
    }

    /// Whether via trimming may reroute a net: complete, routable, not a fan-out, not in a pair
    /// or a length group, no waypoints.
    fn may_trim(&self, n: usize) -> bool {
        if self.nets[n].status != ROUTED || !self.joins_all(n) || !self.routable(n) {
            return false;
        }
        if self.is_fanout(n) || self.nets[n].terms.len() < 2 || self.b.nets[n].pair != 0 {
            return false;
        }
        for g in &self.b.groups {
            for &m in &g.nets {
                if m as usize == n {
                    return false;
                }
            }
        }
        for &(m, _) in &self.hints.waypoints {
            if m as usize == n {
                return false;
            }
        }
        true
    }

    /// Pads joined, and whether all are, for a net as it stands.
    fn standing(&self, net: usize) -> (usize, bool) {
        let all = vec![true; self.nets[net].wires.len()];
        let got = self.pads_reached(net, &all);
        let whole = self.nets[net].status == ROUTED && got == self.nets[net].terms.len();
        (got, whole)
    }

    /// Sets a net's status from its copper after a repair.
    fn settle(&mut self, net: usize) {
        if self.nets[net].wires.is_empty() && self.nets[net].locked.is_empty() {
            self.nets[net].status = FAILED;
            self.nets[net].why = String::from("crowded out when negotiation ended");
            return;
        }
        self.nets[net].status = ROUTED;
        let all = vec![true; self.nets[net].wires.len()];
        let got = self.pads_reached(net, &all);
        let total = self.nets[net].terms.len();
        self.nets[net].why = if got == total {
            String::new()
        } else {
            format!("{} of {} pads joined; no free room was left for the rest", got, total)
        };
    }

    /// Whether repair may work on a net: incomplete, routable, not a fan-out, no waypoints.
    fn wants_repair(&self, n: usize) -> bool {
        let s = self.nets[n].status;
        if !(s == FAILED || (s == ROUTED && !self.joins_all(n))) {
            return false;
        }
        if !self.routable(n) || self.is_fanout(n) || self.nets[n].terms.len() < 2 {
            return false;
        }
        for &(m, _) in &self.hints.waypoints {
            if m as usize == n {
                return false;
            }
        }
        true
    }

    /// Rip-up repair, after `repair`: an incomplete net takes the cheapest way through other
    /// nets (at the full price of sharing, so it crosses as few as it can), those nets are ripped
    /// and fitted again through free room, and the change stays only if more nets end up
    /// complete, or as many with more pads joined. Otherwise everything goes back as it was.
    /// Only nets of no higher priority, unlocked and not fan-outs, may be ripped, at most
    /// `max_victims` per try.
    pub fn rip_repair(&mut self, order: &Vec<usize>, rounds: u32, max_victims: usize) -> Vec<String> {
        let mut report = Vec::new();
        let mut round = 0;
        while round < rounds {
            round += 1;
            let mut gained = false;
            for &n in order {
                if !self.wants_repair(n) || self.late() {
                    continue;
                }
                let prio = self.b.class_of(n as u32).priority as u64 + self.hints.boost(n as u32);
                // Snapshot of n, taken before it moves.
                let mut saved: Vec<(usize, Vec<Vec<u32>>, u8, String)> = Vec::new();
                saved.push((n, self.nets[n].wires.clone(), self.nets[n].status, self.nets[n].why.clone()));
                let (n_got, n_whole) = self.standing(n);
                self.remove_claims(n);
                self.hard = false;
                self.extend_net(n);
                self.add_claims(n);
                // Who does the new copper run into?
                let mut victims: Vec<usize> = Vec::new();
                let mut allowed = true;
                if !self.clashes(n).is_empty() {
                    let mut m = 1;
                    while m < self.nets.len() {
                        if m != n && !self.nets[m].claimed.is_empty() && !self.clashes(m).is_empty() {
                            let pm = self.b.class_of(m as u32).priority as u64 + self.hints.boost(m as u32);
                            if pm > prio || !self.nets[m].locked.is_empty() || self.is_fanout(m) || victims.len() >= max_victims {
                                allowed = false;
                                break;
                            }
                            victims.push(m);
                        }
                        m += 1;
                    }
                }
                let mut before_whole = if n_whole { 1 } else { 0 };
                let mut before_pads = n_got;
                for &v in &victims {
                    let (g, w) = self.standing(v);
                    before_pads += g;
                    if w {
                        before_whole += 1;
                    }
                    saved.push((v, self.nets[v].wires.clone(), self.nets[v].status, self.nets[v].why.clone()));
                }
                let mut keep = false;
                if allowed && self.p.local_iters > 0 {
                    let mut set = vec![n];
                    for &v in &victims {
                        set.push(v);
                    }
                    self.settle(n);
                    self.negotiate_local(&set, self.p.local_iters, 50, None);
                    // Whatever still clashes is given up, wire by wire, as in `legalize`.
                    self.hard = true;
                    let _ = self.legalize(&set);
                    for &m in &set {
                        if self.nets[m].status == ROUTED && self.nets[m].wires.is_empty() && self.nets[m].locked.is_empty() {
                            self.settle(m);
                        }
                    }
                }
                if allowed && self.p.local_iters == 0 {
                    self.hard = true;
                    for &v in &victims {
                        self.remove_claims(v);
                        self.nets[v].wires = Vec::new();
                    }
                    self.settle(n);
                    for &v in &victims {
                        self.extend_net(v);
                        self.add_claims(v);
                        self.settle(v);
                    }
                }
                if allowed {
                    let mut after_whole = 0;
                    let mut after_pads = 0;
                    let mut clean = true;
                    for e in &saved {
                        let (g, w) = self.standing(e.0);
                        after_pads += g;
                        if w {
                            after_whole += 1;
                        }
                        if !self.clashes(e.0).is_empty() {
                            clean = false;
                        }
                    }
                    // Connections first: a small net finished isn't worth half of a supply net.
                    keep = clean && (after_pads > before_pads || (after_pads == before_pads && after_whole > before_whole));
                    if keep {
                        gained = true;
                        let mut names = Vec::new();
                        for &v in &victims {
                            names.push(self.b.nets[v].name.clone());
                        }
                        report.push(format!(
                            "rerouted {} through {}: {} complete nets and {} pads among them, were {} and {}",
                            self.b.nets[n].name,
                            if names.is_empty() { String::from("free room") } else { names.join(", ") },
                            after_whole,
                            after_pads,
                            before_whole,
                            before_pads
                        ));
                    }
                }
                if !keep {
                    for e in &saved {
                        self.remove_claims(e.0);
                    }
                    for e in &saved {
                        self.nets[e.0].wires = e.1.clone();
                        self.nets[e.0].status = e.2;
                        self.nets[e.0].why = e.3.clone();
                    }
                    for e in &saved {
                        if !self.nets[e.0].wires.is_empty() || !self.nets[e.0].locked.is_empty() {
                            self.add_claims(e.0);
                        }
                    }
                }
                self.hard = false;
            }
            if !gained {
                break;
            }
        }
        self.hard = false;
        report
    }

    /// Ends negotiation: while nets clash, give up one clashing wire, with any wire that grew from
    /// it, rather than a whole net. The pick: the lowest priority net first, then the wire whose
    /// loss leaves the fewest pads unjoined, then the one that clears the most clashing cells,
    /// then the longest. The survivors share no cell. Returns a report line per net cut or dropped.
    pub fn legalize(&mut self, order: &Vec<usize>) -> Vec<String> {
        let mut cut: Vec<usize> = Vec::new();
        let mut report = Vec::new();
        // Each net's clashing cells and its best cut. Claims only go away here, so no other cell can start to
        // clash, and the cut holds as long as these cells stay the same.
        type Key = (u64, u64, u64, u64);
        let mut known: Vec<Option<(Vec<(u32, bool, bool)>, Key, Vec<bool>)>> = vec![None; self.nets.len()];
        let mut clean = vec![false; self.nets.len()];
        loop {
            // (priority rank, pads kept, cells cleared, cells lost), the larger the better.
            let mut found = false;
            let mut best_key: Key = (0, 0, 0, 0);
            let mut best_net = 0usize;
            for &n in order {
                if clean[n] || self.nets[n].status != ROUTED || !self.nets[n].locked.is_empty() || self.is_fanout(n) {
                    continue;
                }
                let state = |c: u32| (c, self.load(n as u32, c as usize) >= 2, self.via_load(n as u32, c as usize) >= 2);
                if let Some((_, key, _)) = known[n].as_ref().filter(|x| x.0.iter().all(|c| state(c.0) == *c)) {
                    if !found || *key > best_key {
                        (found, best_key, best_net) = (true, *key, n);
                    }
                    continue;
                }
                let mut clash = self.clashes(n);
                if clash.is_empty() {
                    clean[n] = true;
                    continue;
                }
                clash.sort_unstable();
                known[n] = None;
                let prio = self.b.class_of(n as u32).priority as u64 + self.hints.boost(n as u32);
                let count = self.nets[n].wires.len();
                let mut mine: Option<(Key, Vec<bool>)> = None;
                let mut links: Option<Links> = None;
                let mut k = 0;
                while k < count {
                    let mut cells = Vec::new();
                    self.wire_touched(&self.nets[n].wires[k], &mut cells);
                    let mut hits = 0u64;
                    for &c in &cells {
                        if has(&clash, c) {
                            hits += 1;
                        }
                    }
                    if hits > 0 {
                        let mut gone = vec![false; count];
                        gone[k] = true;
                        let links = links.get_or_insert_with(|| Links::new(self, n));
                        let keep = links.joined(&gone);
                        let kept = links.pads_reached(&keep) as u64;
                        let mut lost = 0u64;
                        let mut m = 0;
                        while m < count {
                            if !keep[m] {
                                lost += self.nets[n].wires[m].len() as u64;
                            }
                            m += 1;
                        }
                        let total = self.nets[n].terms.len() as u64;
                        let key = (1000 - prio.min(999), 1_000_000 - (total - kept.min(total)).min(999_999), hits, lost);
                        if mine.as_ref().is_none_or(|m| key > m.0) {
                            mine = Some((key, keep));
                        }
                    }
                    k += 1;
                }
                if let Some((key, keep)) = mine {
                    if !found || key > best_key {
                        (found, best_key, best_net) = (true, key, n);
                    }
                    known[n] = Some((clash.iter().map(|c| state(*c)).collect(), key, keep));
                }
            }
            if !found {
                break;
            }
            {
                let n = best_net;
                let keep = known[n].take().map(|x| x.2).unwrap_or_default();
                {
                    self.remove_claims(n);
                    let old = std::mem::take(&mut self.nets[n].wires);
                    let mut wires = Vec::new();
                    let mut k = 0;
                    while k < old.len() {
                        if keep[k] {
                            wires.push(old[k].clone());
                        }
                        k += 1;
                    }
                    self.nets[n].wires = wires;
                    if self.nets[n].wires.is_empty() {
                        self.nets[n].status = FAILED;
                        self.nets[n].why = String::from("crowded out when negotiation ended");
                    } else {
                        self.add_claims(n);
                    }
                    let mut seen = false;
                    for &c in &cut {
                        if c == n {
                            seen = true;
                        }
                    }
                    if !seen {
                        cut.push(n);
                    }
                }
            }
        }
        for &n in &cut {
            let name = self.b.nets[n].name.clone();
            if self.nets[n].status == ROUTED {
                let keep = vec![true; self.nets[n].wires.len()];
                let kept = self.pads_reached(n, &keep);
                let total = self.nets[n].terms.len();
                self.nets[n].why = format!("{} of {} pads joined; the rest were crowded out when negotiation ended", kept, total);
                report.push(format!("cut {}: kept {} of {} pads, gave up wires that clashed when negotiation ended", name, kept, total));
            } else {
                report.push(format!("dropped {}: clashed when negotiation ended", name));
            }
        }
        report
    }
}

/// Whether the sorted list holds c.
fn has(sorted: &Vec<u32>, c: u32) -> bool {
    let mut lo = 0;
    let mut hi = sorted.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        if sorted[mid] < c {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo < sorted.len() && sorted[lo] == c
}

/// Whether the point lies on the item's copper: within its box grown by r.
fn on_copper(f: &Item, x: u64, y: u64) -> bool {
    let dx = (if x < f.x { f.x - x } else { x - f.x }).saturating_sub(f.hw) as u128;
    let dy = (if y < f.y { f.y - y } else { y - f.y }).saturating_sub(f.hh) as u128;
    dx * dx + dy * dy <= (f.r as u128) * (f.r as u128)
}
