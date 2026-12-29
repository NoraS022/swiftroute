//! The state file (`.ws`): everything a paused run needs to resume, in text, so that an agent can
//! read it and so that candidates can branch from it.
//!
//!   swiftroute-state 1
//!   board PATH
//!   iter N / best N / since N / param KEY VALUE
//!   net NAME STATUS [why...]
//!   wire NAME i,j,l ...        a routed wire (l is the layer index)
//!   locked NAME i,j,l ...      a wire drawn by an agent
//!   hist c:v c:v ...           history costs, sparse (c is the cell index)
//!   hint ...                   a hint line that keeps applying
//!   verdict ...                the last verdict, for people; it is recomputed, never trusted

use crate::board;
use crate::grid::Grid;
use crate::hints::{self, Hints};
use crate::route::{self, Params, Router};
use crate::text::{header, is, lines, nat, read, string, tuple, write};

fn cells_text(g: &Grid, cells: &Vec<u32>) -> String {
    let mut s = String::new();
    for &c in cells {
        let (i, j, l) = g.ijl(c as usize);
        s.push_str(&format!(" {},{},{}", i, j, l));
    }
    s
}

pub fn save(r: &Router, path: &str, verdict_line: &str) -> Result<(), String> {
    let mut s = String::new();
    s.push_str("swiftroute-state 1\n");
    s.push_str(&format!("board {}\n", r.b.path));
    s.push_str(&format!("grid {} {} {}\n", r.b.pitch, r.b.grid0.0, r.b.grid0.1));
    s.push_str(&format!("iter {}\nbest {}\nsince {}\n", r.iter, if r.best == usize::MAX { 0 } else { r.best }, r.since_best));
    let p = &r.p;
    s.push_str(&format!("param seed {}\nparam via_cost {}\nparam wrong_dir {}\nparam pres {}\n", p.seed, p.via_cost, p.wrong_dir, p.pres));
    s.push_str(&format!("param pres_growth {}\nparam hist_step {}\nparam max_iters {}\n", p.pres_growth, p.hist_step, p.max_iters));
    s.push_str(&format!("param stall_limit {}\nparam dir_mode {}\n", p.stall_limit, p.dir_mode));
    for h in &r.hints.kept {
        s.push_str(&format!("hint {}\n", h));
    }
    for n in (1..r.nets.len()).filter(|n| r.b.narrowed(*n)) {
        s.push_str(&format!("narrow {}\n", r.b.nets[n].name));
    }
    let mut n = 1;
    while n < r.nets.len() {
        let name = &r.b.nets[n].name;
        s.push_str(&format!("net {} {}", name, route::status_name(r.nets[n].status)));
        if !r.nets[n].why.is_empty() {
            s.push_str(&format!(" {}", r.nets[n].why));
        }
        s.push_str("\n");
        for w in &r.nets[n].locked {
            s.push_str(&format!("locked {}{}\n", name, cells_text(&r.g, w)));
        }
        let mut k = 0;
        for w in &r.nets[n].wires {
            s.push_str(&format!("wire {}{}\n", name, cells_text(&r.g, w)));
            k += 1;
            if r.nets[n].wide.len() == r.nets[n].wires.len() {
                let mut t = String::new();
                for v in &r.nets[n].wide[k - 1] {
                    t.push_str(&format!(" {}", v));
                }
                s.push_str(&format!("wide {}{}\n", name, t));
            }
        }
        n += 1;
    }
    let mut line = String::new();
    let mut count = 0;
    let mut c = 0;
    while c < r.hist.len() {
        if r.hist[c] != 0 {
            line.push_str(&format!(" {}:{}", c, r.hist[c]));
            count += 1;
            if count == 24 {
                s.push_str(&format!("hist{}\n", line));
                line = String::new();
                count = 0;
            }
        }
        c += 1;
    }
    if count > 0 {
        s.push_str(&format!("hist{}\n", line));
    }
    s.push_str(&format!("verdict {}\n", verdict_line));
    write(path, &s)
}

fn set_param(p: &mut Params, key: &[u8], v: u64) {
    if is(key, "seed") {
        p.seed = v;
    } else if is(key, "via_cost") {
        p.via_cost = v;
    } else if is(key, "wrong_dir") {
        p.wrong_dir = v;
    } else if is(key, "pres") {
        p.pres = v;
    } else if is(key, "pres_growth") {
        p.pres_growth = v;
    } else if is(key, "hist_step") {
        p.hist_step = v as u32;
    } else if is(key, "max_iters") || is(key, "iters") {
        p.max_iters = v as u32;
    } else if is(key, "stall_limit") || is(key, "stall") {
        p.stall_limit = v as u32;
    } else if is(key, "dir_mode") {
        p.dir_mode = v as u8;
    } else if is(key, "noise_cost") {
        p.noise_cost = v;
    } else if is(key, "room_cost") {
        p.room_cost = v;
    } else if is(key, "rip_rounds") {
        p.rip_rounds = v as u32;
    } else if is(key, "rip_victims") {
        p.rip_victims = v as u32;
    } else if is(key, "incremental") {
        p.incremental = v as u32;
    } else if is(key, "local_iters") {
        p.local_iters = v as u32;
    } else if is(key, "via_trim") {
        p.via_trim = v;
    } else if is(key, "trim_hist") {
        p.trim_hist = v as u32;
    } else if is(key, "trim_wrong") {
        p.trim_wrong = v;
    } else if is(key, "shake") {
        p.shake = v as u32;
    } else if is(key, "shake_victims") {
        p.shake_victims = v as u32;
    } else if is(key, "shake_work") {
        p.shake_work = v;
    } else if is(key, "pair") {
        p.pair = v;
    }
}

fn parse_cells(g: &Grid, words: &[Vec<u8>]) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for w in words {
        let t = tuple(w)?;
        if t.len() != 3 || t[0] < 0 || t[1] < 0 || t[2] < 0 || t[0] as usize >= g.nx || t[1] as usize >= g.ny || t[2] as usize >= g.nl {
            return Err(format!("bad cell `{}`", string(w)));
        }
        out.push(g.at(t[0] as usize, t[1] as usize, t[2] as usize) as u32);
    }
    Ok(out)
}

/// Loads a state, with its board, and applies `extra` hints (from the agent) on top of the kept
/// ones. `board_path` overrides the state's board.
pub fn load(path: &str, extra: Option<&Vec<u8>>, overrides: &Vec<(String, u64)>) -> Result<Router, String> {
    let bytes = read(path)?;
    let all = lines(&bytes);
    if all.is_empty() || !header(&all[0].words[0], "state") {
        return Err(format!("`{}` is not a SwiftRoute state", path));
    }
    let mut board_path = String::new();
    let mut p = Params::default();
    let mut kept = String::new();
    let mut grid = None;
    for line in &all {
        let w = &line.words;
        if is(&w[0], "board") && w.len() > 1 {
            board_path = string(&w[1]);
        } else if is(&w[0], "grid") && w.len() > 3 {
            grid = Some((nat(&w[1])?, nat(&w[2])?, nat(&w[3])?));
        } else if is(&w[0], "param") && w.len() > 2 {
            set_param(&mut p, &w[1], nat(&w[2])?);
        } else if is(&w[0], "hint") {
            let mut k = 1;
            while k < w.len() {
                kept.push_str(&string(&w[k]));
                kept.push_str(" ");
                k += 1;
            }
            kept.push_str("\n");
        }
    }
    let mut b = board::load(&board_path)?;
    // The run may have settled on another grid than the board file's.
    if let Some((pitch, x, y)) = grid {
        if pitch < 2 || pitch % 2 != 0 {
            return Err(format!("`{}`: a grid needs an even pitch", path));
        }
        (b.pitch, b.grid0) = (pitch, (x, y));
    }
    for line in all.iter().filter(|l| is(&l.words[0], "narrow") && l.words.len() > 1) {
        if let Some(n) = b.net_by_name(&line.words[1]) {
            b.narrow(n as usize);
        }
    }
    let g = Grid::new(&b);
    let mut h = Hints::new();
    hints::add(&mut h, &b, &g, kept.as_bytes(), true);
    if let Some(e) = extra {
        hints::add(&mut h, &b, &g, e, true);
    }
    for (k, v) in &h.sets {
        set_param(&mut p, k.as_bytes(), *v);
    }
    for (k, v) in overrides {
        set_param(&mut p, k.as_bytes(), *v);
    }
    let mut r = Router::new(b, p, h);
    for line in &all {
        let w = &line.words;
        if is(&w[0], "iter") && w.len() > 1 {
            r.iter = nat(&w[1])? as u32;
        } else if is(&w[0], "best") && w.len() > 1 {
            r.best = nat(&w[1])? as usize;
        } else if is(&w[0], "since") && w.len() > 1 {
            r.since_best = nat(&w[1])? as u32;
        } else if (is(&w[0], "wire") || is(&w[0], "locked") || is(&w[0], "net")) && w.len() > 2 {
            let n = match r.b.net_by_name(&w[1]) {
                Some(n) => n as usize,
                None => return Err(format!("state line {}: unknown net `{}`", line.number, string(&w[1]))),
            };
            if is(&w[0], "net") {
                let s = &w[2];
                let st = if is(s, "routed") {
                    route::ROUTED
                } else if is(s, "failed") {
                    route::FAILED
                } else if is(s, "blocked") {
                    route::BLOCKED
                } else if is(s, "skipped") {
                    route::SKIPPED
                } else if is(s, "single") {
                    route::SINGLE
                } else {
                    route::OPEN
                };
                // Pours and single pads are decided by the board, not the file.
                if r.nets[n].status != route::SKIPPED && r.nets[n].status != route::SINGLE {
                    r.nets[n].status = st;
                }
            } else {
                let cells = parse_cells(&r.g, &w[2..])?;
                if is(&w[0], "wire") {
                    r.nets[n].wires.push(cells);
                } else {
                    r.nets[n].locked.push(cells);
                }
            }
        } else if is(&w[0], "wide") && w.len() > 2 {
            if let Some(n) = r.b.net_by_name(&w[1]) {
                let mut v = Vec::new();
                for t in &w[2..] {
                    v.push(nat(t)? as u32);
                }
                r.nets[n as usize].wide.push(v);
            }
        } else if is(&w[0], "hist") {
            let mut k = 1;
            while k < w.len() {
                let t = &w[k];
                let mut colon = 0;
                while colon < t.len() && t[colon] != b':' {
                    colon += 1;
                }
                if colon < t.len() {
                    let c = nat(&t[..colon])? as usize;
                    let v = nat(&t[colon + 1..])? as u32;
                    if c < r.hist.len() {
                        r.hist[c] = v;
                    }
                }
                k += 1;
            }
        }
    }
    apply_wire_hints(&mut r);
    let mut n = 1;
    while n < r.nets.len() {
        if !r.nets[n].wires.is_empty() || !r.nets[n].locked.is_empty() {
            r.add_claims(n);
        }
        n += 1;
    }
    Ok(r)
}

/// Locks, unlocks and rip-ups from the hints, applied to the loaded wires.
pub fn apply_wire_hints(r: &mut Router) {
    let unlocks = r.hints.unlocks.clone();
    for &n in &unlocks {
        r.nets[n as usize].locked = Vec::new();
        r.nets[n as usize].status = route::OPEN;
    }
    let rips = r.hints.rips.clone();
    for &n in &rips {
        r.nets[n as usize].wires = Vec::new();
        r.nets[n as usize].status = route::OPEN;
    }
    let locks = std::mem::take(&mut r.hints.locks);
    for (n, cells) in locks {
        let net = n as usize;
        // A hand-drawn wire may only cross cells this net may use.
        let bad = r.wire_faults(n, &cells);
        if bad > 0 {
            r.hints.refused.push(format!(
                "lock {}: {} cell(s) clash with fixed copper or keepouts of other nets; see `swiftroute show`",
                r.b.nets[net].name, bad
            ));
            continue;
        }
        r.nets[net].locked.push(cells);
        // Its other wires are rerouted around it.
        r.nets[net].wires = Vec::new();
        r.nets[net].status = route::OPEN;
    }
    let skips = r.hints.skips.clone();
    for &n in &skips {
        r.nets[n as usize].wires = Vec::new();
        r.nets[n as usize].status = route::SKIPPED;
        r.nets[n as usize].why = String::from("skipped by a hint");
    }
}
