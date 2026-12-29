//! What an agent reads when the router pauses: `ask.md`, with the problem, maps of where it is,
//! and the hints that would help. Also `swiftroute show`, the same maps for any region.

use crate::grid::BLOCK;
use crate::route::{self, Router};
use crate::text::mm;

/// Map symbols, one character per cell.
pub const LEGEND: &str = "`.` free · `#` blocked (keepout, edge, other copper too close) · `:` kept clear around another net · \
lowercase letter: that net's track · UPPERCASE: that net's pad area · `*` via · `!` clash (two nets too close) · \
`?` target pad of the net in question";

const CODES: &[u8] = b"abcdefghijklmnopqrstuvwxyz";

fn upper(c: u8) -> u8 {
    if c >= b'a' && c <= b'z' { c - 32 } else { c }
}

pub struct Map {
    pub text: String,
    pub legend: Vec<(u8, u32)>,
}

impl Router {
    fn code(&self, legend: &mut Vec<(u8, u32)>, net: u32) -> u8 {
        for &(c, n) in legend.iter() {
            if n == net {
                return c;
            }
        }
        if legend.len() >= CODES.len() {
            return b'~';
        }
        let c = CODES[legend.len()];
        legend.push((c, net));
        c
    }

    /// The map of one layer over cells i0..=i1, j0..=j1, at most 100 columns: wider regions show
    /// every `step`-th cell, keeping the most telling symbol of each block.
    pub fn map(&self, layer: usize, i0: usize, j0: usize, i1: usize, j1: usize, focus: u32) -> Map {
        let g = &self.g;
        let i1 = crate::grid::min(i1, g.nx - 1);
        let j1 = crate::grid::min(j1, g.ny - 1);
        let wide = i1 - i0 + 1;
        let tall = j1 - j0 + 1;
        let mut step = 1;
        while wide / step > 100 || tall / step > 60 {
            step += 1;
        }
        // Who has a track (or via) in each cell of this layer.
        let mut track = vec![0u32; g.plane()];
        let mut via = vec![false; g.plane()];
        let mut n = 1;
        while n < self.nets.len() {
            for &c in &self.touched(n) {
                let (i, j, l) = g.ijl(c as usize);
                if l == layer {
                    track[j * g.nx + i] = n as u32;
                }
            }
            for &p in &self.vias(n) {
                via[p as usize] = true;
            }
            n += 1;
        }
        let mut targets = vec![false; g.plane()];
        if focus != 0 {
            for &t in &self.nets[focus as usize].terms {
                for &c in &self.access[t].cells {
                    let (i, j, l) = g.ijl(c as usize);
                    if l == layer {
                        targets[j * g.nx + i] = true;
                    }
                }
            }
        }
        let class0 = if focus != 0 { self.class(focus) } else { 0 };
        let mut legend = Vec::new();
        let mut text = String::new();
        // Column ruler: the column index every 10 map columns.
        let mut ruler = String::from("      ");
        let mut col = 0;
        let mut i = i0;
        while i <= i1 {
            if col % 10 == 0 {
                let label = format!("{}", i);
                ruler.push_str(&label);
                let mut pad = label.len();
                while pad < 10 {
                    ruler.push_str(" ");
                    pad += 1;
                }
            }
            col += 1;
            i += step;
        }
        text.push_str(&ruler);
        text.push_str("\n");
        let mut j = j0;
        while j <= j1 {
            let mut row = format!("{}", j);
            while row.len() < 5 {
                row = format!(" {}", row);
            }
            row.push_str(" ");
            let mut i = i0;
            while i <= i1 {
                // The block's most telling symbol: clash > via > track > target > pad > blocked > kept clear > free.
                let mut best = (0u8, b'.');
                let mut bj = j;
                while bj < j + step && bj <= j1 {
                    let mut bi = i;
                    while bi < i + step && bi <= i1 {
                        let p = bj * g.nx + bi;
                        let at = g.at(bi, bj, layer);
                        let owner = track[p];
                        let a = self.maps.allow[class0][at];
                        let load = if focus != 0 { self.load(focus, at) } else { self.claims[at] as u64 };
                        let sym = if owner != 0 && self.load(owner, at) >= 2 {
                            (7, b'!')
                        } else if via[p] {
                            (6, b'*')
                        } else if owner != 0 {
                            (5, self.code(&mut legend, owner))
                        } else if targets[p] {
                            (4, b'?')
                        } else if a != 0 && a != BLOCK {
                            (3, upper(self.code(&mut legend, a as u32)))
                        } else if a == BLOCK {
                            (2, b'#')
                        } else if load > 0 {
                            (1, b':')
                        } else {
                            (0, b'.')
                        };
                        if sym.0 > best.0 {
                            best = sym;
                        }
                        bi += 1;
                    }
                    bj += 1;
                }
                row.push(best.1 as char);
                i += step;
            }
            text.push_str(&row);
            text.push_str("\n");
            j += step;
        }
        if step > 1 {
            text.push_str(&format!("(each symbol is {}×{} cells)\n", step, step));
        }
        Map { text, legend }
    }

    pub fn legend_text(&self, legend: &Vec<(u8, u32)>) -> String {
        let mut s = String::new();
        for &(c, n) in legend {
            s.push_str(&format!("{}={} ", c as char, self.b.nets[n as usize].name));
        }
        s
    }

    /// Where cell (i, j) is in KiCad, in millimetres.
    pub fn where_mm(&self, i: usize, j: usize) -> String {
        let (x, y) = self.g.center(i, j);
        format!("({}, {}) mm", mm(x as i64 + self.b.origin.0), mm(y as i64 + self.b.origin.1))
    }

    /// The box around a net: its pads, plus its clashing cells, plus a margin.
    pub fn region(&self, net: usize, margin: usize) -> (usize, usize, usize, usize) {
        let mut i0 = usize::MAX;
        let mut j0 = usize::MAX;
        let mut i1 = 0;
        let mut j1 = 0;
        let mut add = |c: u32, g: &crate::grid::Grid| {
            let (i, j, _) = g.ijl(c as usize);
            if i < i0 { i0 = i; }
            if j < j0 { j0 = j; }
            if i > i1 { i1 = i; }
            if j > j1 { j1 = j; }
        };
        // A clashing net: the map is about the clash. Otherwise: the whole net, pads included.
        let clash = self.clashes(net);
        if clash.is_empty() {
            for &t in &self.nets[net].terms {
                for &c in &self.access[t].cells {
                    add(c, &self.g);
                }
            }
        }
        for &c in &clash {
            add(c, &self.g);
        }
        if i0 == usize::MAX {
            return (0, 0, self.g.nx - 1, self.g.ny - 1);
        }
        // Keep the box at least a third as tall as it is wide (and the other way round), so a long
        // flat net still shows the room around it to detour through.
        let w = i1 - i0 + 2 * margin;
        let h = j1 - j0 + 2 * margin;
        let mut mi = margin;
        let mut mj = margin;
        if h * 3 < w {
            mj += (w / 3 - h) / 2;
        }
        if w * 3 < h {
            mi += (h / 3 - w) / 2;
        }
        (i0.saturating_sub(mi), j0.saturating_sub(mj), crate::grid::min(i1 + mi, self.g.nx - 1), crate::grid::min(j1 + mj, self.g.ny - 1))
    }

    /// The nets whose claims cover this net's clashing cells: who it fights with.
    pub fn rivals(&self, net: usize) -> Vec<u32> {
        let clash = self.clashes(net);
        let mut out = Vec::new();
        let mut n = 1;
        while n < self.nets.len() {
            if n != net {
                let cells = self.g.cells() as u32;
                'look: for &c in &self.nets[n].claimed {
                    for &d in &clash {
                        if c % cells == d {
                            out.push(n as u32);
                            break 'look;
                        }
                    }
                }
            }
            n += 1;
        }
        out
    }

    /// The file an agent reads when the router stops to ask. `problems` are the nets in question.
    pub fn ask(&self, why: &str, problems: &Vec<usize>, state_path: &str, out_dir: &str) -> String {
        let mut s = String::new();
        s.push_str("# SwiftRoute: the router asks for help\n\n");
        s.push_str(&format!("**Why it stopped:** {}\n\n", why));
        let (mut routed, mut failed, mut blocked) = (0, 0, 0);
        let mut n = 1;
        while n < self.nets.len() {
            match self.nets[n].status {
                route::ROUTED => routed += 1,
                route::FAILED => failed += 1,
                route::BLOCKED => blocked += 1,
                _ => {}
            }
            n += 1;
        }
        s.push_str(&format!(
            "Iteration {}. Nets routed: {}, failed: {}, blocked: {}. Nets with problems: {} (fewest clashing so far: {}).\n\n",
            self.iter, routed, failed, blocked, problems.len(), if self.best == usize::MAX { 0 } else { self.best }
        ));
        s.push_str(&format!(
            "Grid: {}×{} cells, {} layers, pitch {} mm. Cell (i, j) is at KiCad ({} + i·pitch, {} + j·pitch) mm. Layers: ",
            self.g.nx, self.g.ny, self.g.nl, mm(self.g.pitch as i64),
            mm(self.g.x0 as i64 + self.b.origin.0), mm(self.g.y0 as i64 + self.b.origin.1)
        ));
        let mut l = 0;
        while l < self.g.nl {
            s.push_str(&format!("{}={}{} ", l, self.b.layers[l].name, if self.b.layers[l].plane { " (plane: vias only, not drawn)" } else { "" }));
            l += 1;
        }
        s.push_str("\n\n");
        if !self.hints.refused.is_empty() {
            s.push_str("## Hints that were refused\n\n");
            for r in &self.hints.refused {
                s.push_str(&format!("- {}\n", r));
            }
            s.push_str("\n");
        }
        s.push_str(&format!("Map legend: {}\n\n", LEGEND));
        let detailed = 4;
        let mut shown = 0;
        for &net in problems {
            if shown == detailed {
                s.push_str("## Other nets with problems\n\n");
                let mut k = detailed;
                while k < problems.len() {
                    let other = problems[k];
                    let (i0, j0, i1, j1) = self.region(other, 0);
                    s.push_str(&format!("- `{}` ({}): ", self.b.nets[other].name, route::status_name(self.nets[other].status)));
                    let rivals = self.rivals(other);
                    if !rivals.is_empty() {
                        s.push_str("clashes with");
                        for &r in &rivals {
                            s.push_str(&format!(" `{}`", self.b.nets[r as usize].name));
                        }
                        s.push_str(", ");
                    } else if !self.nets[other].why.is_empty() {
                        s.push_str(&format!("{}, ", self.nets[other].why));
                    }
                    s.push_str(&format!("around cells {},{} to {},{}\n", i0, j0, i1, j1));
                    k += 1;
                }
                s.push_str("\nDraw any of them with `swiftroute show STATE --net NET`.\n\n");
                break;
            }
            shown += 1;
            let name = &self.b.nets[net].name;
            let class = self.b.class_of(net as u32);
            s.push_str(&format!("## Net `{}` ({}), class {}\n\n", name, route::status_name(self.nets[net].status), class.name));
            if !self.nets[net].why.is_empty() {
                s.push_str(&format!("{}\n\n", self.nets[net].why));
            }
            let rivals = self.rivals(net);
            if !rivals.is_empty() {
                s.push_str("Clashes with: ");
                for &r in &rivals {
                    s.push_str(&format!("`{}` ", self.b.nets[r as usize].name));
                }
                s.push_str("\n\n");
            }
            s.push_str("Pads (cells on the grid):\n");
            for &t in &self.nets[net].terms {
                let pad = self.b.fixed[self.b.terminals[t].items[0]];
                let acc = &self.access[t].cells;
                if acc.is_empty() {
                    s.push_str(&format!("- at {}: **no usable cell** (pitch too coarse here, or fully blocked)\n", self.where_mm(0, 0)));
                    let _ = pad;
                    continue;
                }
                let (i, j, l) = self.g.ijl(acc[0] as usize);
                s.push_str(&format!("- {},{},{} at {}{}\n", i, j, l, self.where_mm(i, j), if self.access[t].stub.is_some() { " (reached by a stub)" } else { "" }));
            }
            s.push_str("\n");
            let (i0, j0, i1, j1) = self.region(net, 8);
            let mut l = 0;
            while l < self.g.nl {
                if self.b.layers[l].plane {
                    l += 1;
                    continue;
                }
                let m = self.map(l, i0, j0, i1, j1, net as u32);
                s.push_str(&format!("Layer {} ({}), cells {},{} to {},{}. {}\n\n```\n{}```\n\n",
                    l, self.b.layers[l].name, i0, j0, i1, j1, self.legend_text(&m.legend), m.text));
                l += 1;
            }
        }
        s.push_str("## What you can do\n\n");
        s.push_str(&format!("Write hints to a file (one per line) and run:\n\n```\nswiftroute resume {} --hints HINTS --out {}\n```\n\n", state_path, out_dir));
        s.push_str("Hints (NET is a name or #id; cells are i,j,layer; boxes are i0,j0 i1,j1):\n\n");
        s.push_str("- `lock NET P P ...`: draw a wire yourself through corner points. P is a cell `i,j,L` or `@x,y,L` in KiCad mm. Between corners it runs 45° first, then straight; two corners on one i,j with different layers make a via. It is checked against fixed copper, then kept.\n");
        s.push_str("- `through NET P ...`: make NET pass these points, in order; the router draws the rest.\n");
        s.push_str("- `avoid NET|* L|* i0,j0 i1,j1 COST`: make a box dearer (COST 200–2000) for one net or all.\n");
        s.push_str("- `block L|* i0,j0 i1,j1`: no new copper in a box.\n");
        s.push_str("- `prefer NET L PERCENT`, `vias NET PERCENT`: layer and via costs for one net.\n");
        s.push_str("- `first NET ...`: route these first. `skip NET`: leave it (a pour, or for later). `rip NET`, `unlock NET`.\n");
        s.push_str("- `set iters N`, `set stall N`, `set via_cost N`: more patience or other costs. `finish`: stop and keep what routes cleanly.\n\n");
        s.push_str("`swiftroute show STATE --layer L --box i0,j0 i1,j1 [--net NET]` draws any region. Run `swiftroute help` for more.\n");
        s
    }
}
