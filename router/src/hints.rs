//! Hints: what an agent (or a person) tells the router between runs. One per line; see
//! docs/FORMATS.md and skill/SKILL.md. Cells are `i,j,l` (column, row, layer index or name).
//!
//!   lock NET P P ...             draw a wire by hand through corner points P; it is checked,
//!                                then never ripped up. P is a cell `i,j,L` or `@x,y,L` in KiCad
//!                                mm; between corners the wire runs 45° then straight, and two
//!                                corners at one i,j on two layers make a via
//!   through NET P ...            route NET through these points, in order
//!   block L|* i0,j0 i1,j1        no new copper in this box
//!   avoid NET|* L|* i0,j0 i1,j1 COST   extra cost per cell in this box
//!   prefer NET L PERCENT         cost of layer L for NET, in percent (50 = cheaper, 300 = dearer)
//!   vias NET PERCENT             via cost for NET, in percent
//!   first NET ...                route these nets first, in this order
//!   skip NET                     leave NET unrouted (for a pour, or to draw it later)
//!   unlock NET                   forget NET's locked wires
//!   rip NET                      reroute NET from scratch on resume
//!   set KEY VALUE                via_cost, wrong_dir, iters, stall, pres, seed
//!   finish                       stop negotiating; legalise and finish with what there is

use crate::board::Board;
use crate::grid::Grid;
use crate::text::{is, lines, nat, string, tuple, Line};

pub struct Avoid {
    pub net: u32,
    pub layer: i64,
    pub i0: usize,
    pub j0: usize,
    pub i1: usize,
    pub j1: usize,
    pub cost: u32,
}

pub struct Hints {
    /// Every accepted line, kept so that a resumed run applies it again.
    pub kept: Vec<String>,
    pub locks: Vec<(u32, Vec<u32>)>,
    pub waypoints: Vec<(u32, u32)>,
    pub blocks: Vec<(i64, usize, usize, usize, usize)>,
    pub avoids: Vec<Avoid>,
    pub prefer: Vec<(u32, usize, u64)>,
    pub via_pcts: Vec<(u32, u64)>,
    pub firsts: Vec<u32>,
    pub skips: Vec<u32>,
    pub unlocks: Vec<u32>,
    pub rips: Vec<u32>,
    pub sets: Vec<(String, u64)>,
    pub finish: bool,
    /// Lines that were refused, with the reason, for the next ask file.
    pub refused: Vec<String>,
}

impl Hints {
    pub fn new() -> Hints {
        Hints {
            kept: Vec::new(),
            locks: Vec::new(),
            waypoints: Vec::new(),
            blocks: Vec::new(),
            avoids: Vec::new(),
            prefer: Vec::new(),
            via_pcts: Vec::new(),
            firsts: Vec::new(),
            skips: Vec::new(),
            unlocks: Vec::new(),
            rips: Vec::new(),
            sets: Vec::new(),
            finish: false,
            refused: Vec::new(),
        }
    }

    pub fn layer_pct(&self, net: u32, l: usize) -> u64 {
        let mut p = 100;
        for &(n, layer, pct) in &self.prefer {
            if n == 0 && layer == l {
                p = pct;
            }
        }
        for &(n, layer, pct) in &self.prefer {
            if n == net && layer == l {
                p = pct;
            }
        }
        p
    }

    pub fn via_pct(&self, net: u32) -> u64 {
        let mut p = 100;
        for &(n, pct) in &self.via_pcts {
            if n == net {
                p = pct;
            }
        }
        p
    }

    pub fn avoid_cost(&self, net: u32, g: &Grid, c: usize) -> u64 {
        if self.avoids.is_empty() {
            return 0;
        }
        let (i, j, l) = g.ijl(c);
        let mut cost = 0;
        for a in &self.avoids {
            if a.net == net && (a.layer < 0 || a.layer as usize == l) && i >= a.i0 && i <= a.i1 && j >= a.j0 && j <= a.j1 {
                cost += a.cost as u64;
            }
        }
        cost
    }

    /// Nets named by `first` rank above every class priority, earliest highest.
    pub fn boost(&self, net: u32) -> u64 {
        let mut k = 0;
        while k < self.firsts.len() {
            if self.firsts[k] == net {
                return 2000 - k as u64;
            }
            k += 1;
        }
        0
    }

    pub fn skipped(&self, net: u32) -> bool {
        for &n in &self.skips {
            if n == net {
                return true;
            }
        }
        false
    }
}

fn cell(b: &Board, g: &Grid, word: &[u8]) -> Result<u32, String> {
    // `i,j,l` where l may be a layer name: split at the second comma.
    let mut commas = Vec::new();
    let mut k = 0;
    while k < word.len() {
        if word[k] == b',' {
            commas.push(k);
        }
        k += 1;
    }
    if commas.len() != 2 {
        return Err(format!("`{}` is not a cell i,j,layer", string(word)));
    }
    let ij = tuple(&word[..commas[1]])?;
    let l = match b.layer_by_name(&word[commas[1] + 1..]) {
        Some(l) => l,
        None => return Err(format!("unknown layer in `{}`", string(word))),
    };
    if ij[0] < 0 || ij[1] < 0 || ij[0] as usize >= g.nx || ij[1] as usize >= g.ny {
        return Err(format!("cell `{}` is off the grid ({}×{})", string(word), g.nx, g.ny));
    }
    Ok(g.at(ij[0] as usize, ij[1] as usize, l) as u32)
}

/// A point of a drawn wire: a cell `i,j,L`, or `@x,y,L` in KiCad mm (the nearest cell).
fn point(b: &Board, g: &Grid, word: &[u8]) -> Result<u32, String> {
    if word.is_empty() || word[0] != b'@' {
        return cell(b, g, word);
    }
    let mut commas = Vec::new();
    let mut k = 1;
    while k < word.len() {
        if word[k] == b',' {
            commas.push(k);
        }
        k += 1;
    }
    if commas.len() != 2 {
        return Err(format!("`{}` is not a point @x,y,layer (mm)", string(word)));
    }
    let x = crate::text::parse_mm(&word[1..commas[0]])? - b.origin.0;
    let y = crate::text::parse_mm(&word[commas[0] + 1..commas[1]])? - b.origin.1;
    let l = match b.layer_by_name(&word[commas[1] + 1..]) {
        Some(l) => l,
        None => return Err(format!("unknown layer in `{}`", string(word))),
    };
    if x < 0 || y < 0 {
        return Err(format!("`{}` is off the board", string(word)));
    }
    let (i, j) = g.nearest(x as u64, y as u64);
    Ok(g.at(i, j, l) as u32)
}

/// Corner points to a wire, one cell per step: between two corners, 45° steps while both axes
/// differ, then straight. Two corners at the same i,j on different layers make a via.
pub fn expand(g: &Grid, corners: &Vec<u32>) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    if corners.is_empty() {
        return Ok(out);
    }
    out.push(corners[0]);
    let mut k = 1;
    while k < corners.len() {
        let (mut i, mut j, l) = g.ijl(corners[k - 1] as usize);
        let (i2, j2, l2) = g.ijl(corners[k] as usize);
        if l != l2 {
            if i != i2 || j != j2 {
                return Err(format!(
                    "a layer change from {},{},{} to {},{},{} must stay on one cell (that is the via)",
                    i, j, l, i2, j2, l2
                ));
            }
            out.push(corners[k]);
        } else {
            while i != i2 || j != j2 {
                if i < i2 {
                    i += 1;
                } else if i > i2 {
                    i -= 1;
                }
                if j < j2 {
                    j += 1;
                } else if j > j2 {
                    j -= 1;
                }
                // Once one axis is done, the other goes straight.
                out.push(g.at(i, j, l) as u32);
            }
        }
        k += 1;
    }
    Ok(out)
}

fn corner(g: &Grid, word: &[u8]) -> Result<(usize, usize), String> {
    let ij = tuple(word)?;
    if ij.len() != 2 || ij[0] < 0 || ij[1] < 0 {
        return Err(format!("`{}` is not a corner i,j", string(word)));
    }
    Ok((crate::grid::min(ij[0] as usize, g.nx - 1), crate::grid::min(ij[1] as usize, g.ny - 1)))
}

fn layer_or_all(b: &Board, word: &[u8]) -> Result<i64, String> {
    if is(word, "*") {
        return Ok(-1);
    }
    match b.layer_by_name(word) {
        Some(l) => Ok(l as i64),
        None => Err(format!("unknown layer `{}`", string(word))),
    }
}

fn net(b: &Board, word: &[u8]) -> Result<u32, String> {
    match b.net_by_name(word) {
        Some(n) => Ok(n),
        None => Err(format!("unknown net `{}`", string(word))),
    }
}

fn need(line: &Line, n: usize) -> Result<(), String> {
    if line.words.len() < n {
        Err(String::from("too few fields"))
    } else {
        Ok(())
    }
}

/// Whether consecutive cells of a hand-drawn wire are 8-neighbours or a via.
fn wire_ok(g: &Grid, cells: &Vec<u32>) -> Result<(), String> {
    let mut k = 0;
    while k + 1 < cells.len() {
        let (i, j, l) = g.ijl(cells[k] as usize);
        let (i2, j2, l2) = g.ijl(cells[k + 1] as usize);
        let di = if i < i2 { i2 - i } else { i - i2 };
        let dj = if j < j2 { j2 - j } else { j - j2 };
        let ok = if l == l2 { di <= 1 && dj <= 1 && di + dj > 0 } else { di == 0 && dj == 0 };
        if !ok {
            return Err(format!("cells {} and {} of the wire are not neighbours (expand long runs: every step is one cell, a via keeps i,j)", k + 1, k + 2));
        }
        k += 1;
    }
    Ok(())
}

fn one(h: &mut Hints, b: &Board, g: &Grid, line: &Line) -> Result<(), String> {
    let w = &line.words;
    let k = &w[0];
    if is(k, "lock") || is(k, "through") {
        need(line, 3)?;
        let n = net(b, &w[1])?;
        let mut cells = Vec::new();
        let mut j = 2;
        while j < w.len() {
            cells.push(point(b, g, &w[j])?);
            j += 1;
        }
        if is(k, "lock") {
            let wire = expand(g, &cells)?;
            wire_ok(g, &wire)?;
            h.locks.push((n, wire));
        } else {
            for &c in &cells {
                h.waypoints.push((n, c));
            }
        }
    } else if is(k, "block") {
        need(line, 4)?;
        let l = layer_or_all(b, &w[1])?;
        let (i0, j0) = corner(g, &w[2])?;
        let (i1, j1) = corner(g, &w[3])?;
        h.blocks.push((l, crate::grid::min(i0, i1), crate::grid::min(j0, j1), crate::grid::max(i0, i1), crate::grid::max(j0, j1)));
    } else if is(k, "avoid") {
        need(line, 6)?;
        let n = if is(&w[1], "*") { 0 } else { net(b, &w[1])? };
        let l = layer_or_all(b, &w[2])?;
        let (i0, j0) = corner(g, &w[3])?;
        let (i1, j1) = corner(g, &w[4])?;
        let cost = nat(&w[5])? as u32;
        h.avoids.push(Avoid {
            net: n,
            layer: l,
            i0: crate::grid::min(i0, i1),
            j0: crate::grid::min(j0, j1),
            i1: crate::grid::max(i0, i1),
            j1: crate::grid::max(j0, j1),
            cost,
        });
    } else if is(k, "prefer") {
        need(line, 4)?;
        // `*` (kept as net 0) applies to every net; a named net's own line wins over it.
        let n = if is(&w[1], "*") { 0 } else { net(b, &w[1])? };
        let l = layer_or_all(b, &w[2])?;
        let pct = nat(&w[3])?;
        if l < 0 {
            return Err(String::from("prefer needs one layer"));
        }
        h.prefer.push((n, l as usize, pct));
    } else if is(k, "vias") {
        need(line, 3)?;
        let n = net(b, &w[1])?;
        h.via_pcts.push((n, nat(&w[2])?));
    } else if is(k, "first") {
        let mut j = 1;
        while j < w.len() {
            let n = net(b, &w[j])?;
            h.firsts.push(n);
            j += 1;
        }
    } else if is(k, "skip") || is(k, "unlock") || is(k, "rip") {
        need(line, 2)?;
        let n = net(b, &w[1])?;
        if is(k, "skip") {
            h.skips.push(n);
        } else if is(k, "unlock") {
            h.unlocks.push(n);
        } else {
            h.rips.push(n);
        }
    } else if is(k, "set") {
        need(line, 3)?;
        let key = string(&w[1]);
        let known: [&str; 23] = [
            "via_cost", "wrong_dir", "iters", "max_iters", "stall", "stall_limit", "pres", "pres_growth", "hist_step", "seed",
            "noise_cost", "room_cost", "rip_rounds", "rip_victims", "incremental", "local_iters", "via_trim", "trim_hist", "trim_wrong", "shake", "shake_victims", "shake_work", "pair",
        ];
        let mut ok = false;
        let mut q = 0;
        while q < known.len() {
            if crate::text::same(&key, known[q]) {
                ok = true;
            }
            q += 1;
        }
        if !ok {
            return Err(format!("unknown setting `{}`", key));
        }
        h.sets.push((key, nat(&w[2])?));
    } else if is(k, "finish") {
        h.finish = true;
    } else {
        return Err(format!("unknown hint `{}`", string(k)));
    }
    Ok(())
}

fn joined(line: &Line) -> String {
    let mut s = String::new();
    let mut k = 0;
    while k < line.words.len() {
        if k > 0 {
            s.push_str(" ");
        }
        s.push_str(&string(&line.words[k]));
        k += 1;
    }
    s
}

/// Reads hint lines into `h`. A bad line is refused with its reason, and the rest still apply.
/// `persist` says whether accepted lines are kept for later runs (`finish`, `rip` and `unlock` act
/// once; locks are kept as wires in the state instead).
pub fn add(h: &mut Hints, b: &Board, g: &Grid, bytes: &[u8], persist: bool) {
    for line in lines(bytes) {
        match one(h, b, g, &line) {
            Ok(()) => {
                let k = &line.words[0];
                let once = is(k, "finish") || is(k, "rip") || is(k, "unlock") || is(k, "lock");
                if persist && !once {
                    h.kept.push(joined(&line));
                }
            }
            Err(e) => h.refused.push(format!("`{}`: {}", joined(&line), e)),
        }
    }
}
