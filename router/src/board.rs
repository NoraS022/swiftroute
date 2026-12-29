//! The board as the router sees it, read from a `.wb` file that `bridge/kicad_bridge.py export`
//! writes. See docs/FORMATS.md. All lengths are nanometres from the area's corner.

use crate::text::{header, is, lines, nat, read, string, Line};
use swiftroute_check::{Area, Item, DRILL, VIA};

pub const ANY: u8 = 0;
pub const ACROSS: u8 = 1; // prefers moves along x
pub const DOWN: u8 = 2; // prefers moves along y

#[derive(Clone)]
pub struct Layer {
    pub name: String,
    pub dir: u8,
    /// A plane (a pour that covers the layer): vias may pass, tracks may not.
    pub plane: bool,
}

#[derive(Clone)]
pub struct Class {
    pub name: String,
    /// Track width on each layer, for impedance control.
    pub width: Vec<u64>,
    pub clearance: u64,
    pub via_d: u64,
    pub via_drill: u64,
    /// Gap between the two tracks of a differential pair; 0 means the clearance.
    pub gap: u64,
    pub priority: u32,
    pub max_vias: u32,
    /// Noisy nets are kept away from quiet ones by an extra cost.
    pub noisy: bool,
    pub quiet: bool,
    /// Left to a copper pour: not routed.
    pub pour: bool,
    /// Cost of each layer, in percent of the normal cost.
    pub layer_cost: Vec<u32>,
}

/// Ends the name of a class made by `Board::narrow`.
const NARROW: &str = "~narrow";

#[derive(Clone)]
pub struct Net {
    pub name: String,
    pub class: usize,
    /// The other net of a differential pair, or 0.
    pub pair: u32,
    /// Whether this is the second (N) net of its pair, routed after its partner.
    pub follower: bool,
    /// Connected by a copper pour in KiCad, so not routed here.
    pub pour: bool,
    /// Layers (a mask) on which the net has a zone. A pour net's pad on none of these layers
    /// needs a via down to one: its fan-out.
    pub zones: u32,
    /// From the electrical spec, each 0 to 100: how much the net's length matters, how much noise
    /// it makes, how much it minds.
    pub short: u64,
    pub loud: u64,
    pub soft: u64,
    /// Vias to put side by side wherever the net changes layers.
    pub vias: u64,
    /// The width its current asks for on each layer; empty if the class's width will do.
    pub want: Vec<u64>,
    /// Price of each layer for this net, in percent; empty for 100.
    pub price: Vec<u64>,
}

/// What must be connected: a pad, or an island of copper that is already joined (pads and kept
/// tracks). Indices into `fixed`; the first is the island's main pad.
#[derive(Clone)]
pub struct Terminal {
    pub net: u32,
    pub items: Vec<usize>,
}

#[derive(Clone)]
pub struct Group {
    pub name: String,
    pub target: u64,
    pub tolerance: u64,
    pub nets: Vec<u32>,
}

#[derive(Clone)]
pub struct Board {
    pub path: String,
    /// The KiCad position of this file's (0, 0), to write routes back.
    pub origin: (i64, i64),
    pub area: Area,
    pub pitch: u64,
    /// The position of cell (0, 0).
    pub grid0: (u64, u64),
    /// The grid was asked for: a run may not take another.
    pub own_grid: bool,
    pub hole_clearance: u64,
    /// The narrowest track that may lead into a fine pin; 0 if the file doesn't say. From a `#neck`
    /// line, which older programs take for a comment.
    pub neck: u64,
    /// Hole to other copper; 0 if the file doesn't say. From a `#copper_to_hole` line.
    pub copper_to_hole: u64,
    pub layers: Vec<Layer>,
    pub classes: Vec<Class>,
    /// Indexed by net id; net 0 is a placeholder for keepouts.
    pub nets: Vec<Net>,
    pub fixed: Vec<Item>,
    /// The name of each fixed item that is a pad, such as U1.4; empty for the others.
    pub pins: Vec<String>,
    pub terminals: Vec<Terminal>,
    pub groups: Vec<Group>,
    /// Pour guards: (layers, x, y, hw, hh) boxes where no new track may run, so that no track
    /// splits a pour. Vias may pass through: a pour fills around a via. The router alone obeys
    /// them; they are not copper, so the checker does not see them.
    pub guards: Vec<(u32, u64, u64, u64, u64)>,
    /// Height of each layer over the ground nearest to it.
    pub height: Vec<u64>,
    /// Layers with no plane between them, and how far apart they are.
    pub near: Vec<(usize, usize, u64)>,
    /// Fixed copper that makes or minds noise: (layers, x, y, hw, hh, minds, level).
    pub hums: Vec<(u32, u64, u64, u64, u64, bool, u64)>,
}

impl Board {
    /// The clearance around a via: its net's, or more where the ring is so thin that the hole would come
    /// closer to other copper than holes may.
    pub fn via_clearance(&self, clearance: u64, via_d: u64, drill: u64) -> u64 {
        clearance.max(self.copper_to_hole.saturating_sub(via_d.saturating_sub(drill) / 2))
    }

    /// The same board on a grid of another pitch.
    pub fn regrid(&mut self, pitch: u64) {
        let shift = |g: u64, from: u64| from + (g - from) % pitch;
        self.grid0 = (shift(self.grid0.0, self.area.x0.min(self.grid0.0)), shift(self.grid0.1, self.area.y0.min(self.grid0.1)));
        self.pitch = pitch;
    }

    /// How many cells a grid of pitch p has.
    pub fn cells(&self, p: u64) -> u64 {
        (self.area.x1 - self.area.x0) / p.max(1) * ((self.area.y1 - self.area.y0) / p.max(1)) * self.layers.len() as u64
    }

    /// Whether a grid this fine is still sensible: a board shouldn't need gigabytes for a second try.
    pub fn fine_enough(&self, p: u64) -> bool {
        // The router's maps take about this much a cell.
        p >= 50_000 && self.cells(p) * (40 + 36 * self.classes.len() as u64) <= 1_000_000_000
    }

    /// Other pitches worth a try when nets are left open: the ones on which the tightest tracks run side
    /// by side without waste, straight (a quarter or a half of width + clearance) or slanted (√2 of that).
    pub fn other_pitches(&self) -> Vec<u64> {
        let mut used: Vec<bool> = vec![false; self.classes.len()];
        self.nets.iter().skip(1).filter(|n| !n.pour).for_each(|n| used[n.class] = true);
        let tight = self.classes.iter().zip(&used).filter(|c| *c.1).map(|c| c.0.width.iter().min().unwrap_or(&0) + c.0.clearance).min().unwrap_or(0);
        let mut out: Vec<u64> = Vec::new();
        for p in [tight as f64 / 4.0, tight as f64 / 8f64.sqrt(), tight as f64 / 2.0] {
            // Even, and in steps that a session file can write.
            let p = (p / 200.0 - 0.001).ceil() as u64 * 200;
            if self.fine_enough(p) && out.iter().chain([&self.pitch]).all(|q| p.abs_diff(*q) * 40 > p) {
                out.push(p);
            }
        }
        out
    }

    /// Gives a net the board's narrowest track, in a class of its own kind. False if it has that already,
    /// or if its width matters: for the current it carries, or for the impedance of a pair.
    pub fn narrow(&mut self, net: usize) -> bool {
        let (old, neck) = (self.nets[net].class, self.neck);
        if neck == 0 || !self.nets[net].want.is_empty() || self.nets[net].pair != 0 || self.classes[old].width.iter().all(|w| *w <= neck) {
            return false;
        }
        let name = format!("{}{}", self.classes[old].name, NARROW);
        let k = self.classes.iter().position(|c| c.name == name).unwrap_or_else(|| {
            let mut c = self.classes[old].clone();
            c.name = name;
            c.width.iter_mut().for_each(|w| *w = neck.min(*w));
            self.classes.push(c);
            self.classes.len() - 1
        });
        self.nets[net].class = k;
        true
    }

    pub fn narrowed(&self, net: usize) -> bool {
        self.classes[self.nets[net].class].name.ends_with(NARROW)
    }

    /// The board without its copper: layers, classes, nets, noise and guards.
    pub fn shell(&self) -> Board {
        Board {
            path: self.path.clone(),
            origin: self.origin,
            area: self.area,
            pitch: self.pitch,
            grid0: self.grid0,
            own_grid: self.own_grid,
            hole_clearance: self.hole_clearance,
            neck: self.neck,
            copper_to_hole: self.copper_to_hole,
            layers: self.layers.clone(),
            classes: self.classes.clone(),
            nets: self.nets.clone(),
            fixed: Vec::new(),
            pins: Vec::new(),
            terminals: Vec::new(),
            groups: Vec::new(),
            guards: self.guards.clone(),
            height: self.height.clone(),
            near: self.near.clone(),
            hums: self.hums.clone(),
        }
    }

    pub fn copper_mask(&self) -> u32 {
        (1u32 << self.layers.len()) - 1
    }

    pub fn net_by_name(&self, name: &[u8]) -> Option<u32> {
        if !name.is_empty() && name[0] == b'#' {
            return match nat(&name[1..]) {
                Ok(v) if (v as usize) < self.nets.len() && v > 0 => Some(v as u32),
                _ => None,
            };
        }
        let mut id = 1;
        while id < self.nets.len() {
            if self.nets[id].name.as_bytes() == name {
                return Some(id as u32);
            }
            id += 1;
        }
        None
    }

    pub fn class_of(&self, net: u32) -> &Class {
        &self.classes[self.nets[net as usize].class]
    }

    pub fn width(&self, net: u32, layer: usize) -> u64 {
        self.class_of(net).width[layer]
    }

    pub fn layer_by_name(&self, name: &[u8]) -> Option<usize> {
        let mut k = 0;
        while k < self.layers.len() {
            if self.layers[k].name.as_bytes() == name {
                return Some(k);
            }
            k += 1;
        }
        match nat(name) {
            Ok(v) if (v as usize) < self.layers.len() => Some(v as usize),
            _ => None,
        }
    }
}

fn err(line: &Line, what: &str) -> String {
    format!("board line {}: {}", line.number, what)
}

fn word<'a>(line: &'a Line, k: usize) -> Result<&'a [u8], String> {
    if k < line.words.len() {
        Ok(&line.words[k])
    } else {
        Err(err(line, "too few fields"))
    }
}

fn num(line: &Line, k: usize) -> Result<u64, String> {
    match nat(word(line, k)?) {
        Ok(v) => Ok(v),
        Err(e) => Err(err(line, &e)),
    }
}

fn item(line: &Line, start: usize, net: u32, layers: u32) -> Result<Item, String> {
    Ok(Item {
        net,
        layers,
        x: num(line, start)?,
        y: num(line, start + 1)?,
        hw: num(line, start + 2)?,
        hh: num(line, start + 3)?,
        r: num(line, start + 4)?,
        clr: num(line, start + 5)?,
    })
}

fn find_class(classes: &Vec<Class>, name: &[u8]) -> Option<usize> {
    let mut k = 0;
    while k < classes.len() {
        if classes[k].name.as_bytes() == name {
            return Some(k);
        }
        k += 1;
    }
    None
}

/// A number that the file gives in a comment, so that older programs can still read it.
fn aside(bytes: &[u8], word: &[u8]) -> u64 {
    for line in bytes.split(|c| *c == b'\n') {
        if let Some(v) = line.strip_prefix(word) {
            return nat(v.trim_ascii()).unwrap_or(0) as u64;
        }
    }
    0
}

pub fn load(path: &str) -> Result<Board, String> {
    let bytes = read(path)?;
    let all = lines(&bytes);
    if all.is_empty() || !header(&all[0].words[0], "board") {
        return Err(format!("`{}` is not a SwiftRoute board (first line must be `swiftroute-board 1`)", path));
    }
    let mut b = Board {
        path: String::from(path),
        origin: (0, 0),
        area: Area { x0: 0, y0: 0, x1: 0, y1: 0 },
        pitch: 0,
        grid0: (0, 0),
        own_grid: false,
        hole_clearance: 0,
        neck: aside(&bytes, b"#neck "),
        copper_to_hole: aside(&bytes, b"#copper_to_hole "),
        layers: Vec::new(),
        classes: Vec::new(),
        nets: Vec::new(),
        fixed: Vec::new(),
        pins: Vec::new(),
        terminals: Vec::new(),
        groups: Vec::new(),
        guards: Vec::new(),
        height: Vec::new(),
        near: Vec::new(),
        hums: Vec::new(),
    };
    b.nets.push(Net { name: String::from("(keepout)"), class: 0, pair: 0, follower: false, pour: false, zones: 0, short: 0, loud: 0, soft: 0, vias: 1, want: Vec::new(), price: Vec::new() });
    let mut grid_given = false;
    // (net, island) of each terminal so far.
    let mut islands: Vec<(u32, u64)> = Vec::new();
    let mut k = 1;
    while k < all.len() {
        let line = &all[k];
        k += 1;
        let w = &line.words[0];
        if is(w, "origin") {
            let x = crate::text::int(word(line, 1)?).map_err(|e| err(line, &e))?;
            let y = crate::text::int(word(line, 2)?).map_err(|e| err(line, &e))?;
            b.origin = (x, y);
        } else if is(w, "area") {
            b.area = Area { x0: num(line, 1)?, y0: num(line, 2)?, x1: num(line, 3)?, y1: num(line, 4)? };
        } else if is(w, "pitch") {
            b.pitch = num(line, 1)?;
        } else if is(w, "grid") {
            b.grid0 = (num(line, 1)?, num(line, 2)?);
            grid_given = true;
        } else if is(w, "hole_clearance") {
            b.hole_clearance = num(line, 1)?;
        } else if is(w, "layer") {
            if b.layers.len() >= 29 {
                return Err(err(line, "at most 29 copper layers"));
            }
            let d = word(line, 2)?;
            let dir = if is(d, "h") { ACROSS } else if is(d, "v") { DOWN } else { ANY };
            let plane = line.words.len() > 3 && is(&line.words[3], "plane");
            b.layers.push(Layer { name: string(word(line, 1)?), dir, plane });
        } else if is(w, "class") {
            let nl = b.layers.len();
            if nl == 0 {
                return Err(err(line, "`layer` lines must come before classes"));
            }
            let mut c = Class {
                name: string(word(line, 1)?),
                width: Vec::new(),
                clearance: 0,
                via_d: 0,
                via_drill: 0,
                gap: 0,
                priority: 0,
                max_vias: 1000,
                noisy: false,
                quiet: false,
                pour: false,
                layer_cost: Vec::new(),
            };
            let mut width = 0;
            let mut per_layer: Vec<(usize, u64)> = Vec::new();
            let mut costs: Vec<(usize, u32)> = Vec::new();
            let mut j = 2;
            while j < line.words.len() {
                let key = &line.words[j];
                if is(key, "width") {
                    width = num(line, j + 1)?;
                    j += 2;
                } else if is(key, "clearance") {
                    c.clearance = num(line, j + 1)?;
                    j += 2;
                } else if is(key, "via") {
                    c.via_d = num(line, j + 1)?;
                    c.via_drill = num(line, j + 2)?;
                    j += 3;
                } else if is(key, "gap") {
                    c.gap = num(line, j + 1)?;
                    j += 2;
                } else if is(key, "priority") {
                    c.priority = num(line, j + 1)? as u32;
                    j += 2;
                } else if is(key, "max_vias") {
                    c.max_vias = num(line, j + 1)? as u32;
                    j += 2;
                } else if is(key, "noisy") {
                    c.noisy = true;
                    j += 1;
                } else if is(key, "quiet") {
                    c.quiet = true;
                    j += 1;
                } else if is(key, "pour") {
                    c.pour = true;
                    j += 1;
                } else if is(key, "layer_width") {
                    let l = num(line, j + 1)? as usize;
                    per_layer.push((l, num(line, j + 2)?));
                    j += 3;
                } else if is(key, "layer_cost") {
                    let l = num(line, j + 1)? as usize;
                    costs.push((l, num(line, j + 2)? as u32));
                    j += 3;
                } else {
                    return Err(err(line, &format!("unknown class field `{}`", string(key))));
                }
            }
            if width == 0 || c.via_d == 0 || c.via_drill == 0 {
                return Err(err(line, "a class needs `width` and `via D DRILL`"));
            }
            let mut l = 0;
            while l < nl {
                c.width.push(width);
                c.layer_cost.push(100);
                l += 1;
            }
            for &(l, w2) in &per_layer {
                if l < nl {
                    c.width[l] = w2;
                }
            }
            for &(l, p) in &costs {
                if l < nl {
                    c.layer_cost[l] = p;
                }
            }
            b.classes.push(c);
        } else if is(w, "net") {
            let id = num(line, 1)? as usize;
            if id != b.nets.len() {
                return Err(err(line, "nets must be numbered 1, 2, 3, ... in order"));
            }
            if id >= crate::grid::BLOCK as usize {
                return Err(err(line, "too many nets: 65534 at most"));
            }
            let class = match find_class(&b.classes, word(line, 3)?) {
                Some(c) => c,
                None => return Err(err(line, "unknown class (define classes before nets)")),
            };
            let pour = line.words.len() > 4 && is(&line.words[4], "pour");
            b.nets.push(Net { name: string(word(line, 2)?), class, pair: 0, follower: false, pour, zones: 0,
                short: 0,
                loud: if b.classes[class].noisy { 100 } else { 0 },
                soft: if b.classes[class].quiet { 100 } else { 0 },
                vias: 1,
                want: Vec::new(),
                price: Vec::new(),
            });
        } else if is(w, "zone") {
            let n = match b.net_by_name(word(line, 1)?) {
                Some(n) => n,
                None => return Err(err(line, "unknown net")),
            };
            let l = match b.layer_by_name(word(line, 2)?) {
                Some(l) => l,
                None => return Err(err(line, "unknown layer (define layers before zones)")),
            };
            b.nets[n as usize].zones |= 1 << l;
        } else if is(w, "pair") {
            let p = b.net_by_name(word(line, 1)?);
            let n = b.net_by_name(word(line, 2)?);
            match (p, n) {
                (Some(p), Some(n)) if p != n => {
                    b.nets[p as usize].pair = n;
                    b.nets[n as usize].pair = p;
                    b.nets[n as usize].follower = true;
                }
                _ => return Err(err(line, "pair needs two different known nets")),
            }
        } else if is(w, "group") {
            let mut g = Group {
                name: string(word(line, 1)?),
                target: num(line, 2)?,
                tolerance: num(line, 3)?,
                nets: Vec::new(),
            };
            let mut j = 4;
            while j < line.words.len() {
                match b.net_by_name(&line.words[j]) {
                    Some(n) => g.nets.push(n),
                    None => return Err(err(line, "unknown net in group")),
                }
                j += 1;
            }
            b.groups.push(g);
        } else if is(w, "pad") || is(w, "item") {
            let net = num(line, 1)? as u32;
            if net as usize >= b.nets.len() {
                return Err(err(line, "unknown net id"));
            }
            let layers = num(line, 2)? as u32;
            let it = item(line, 3, net, layers)?;
            if is(w, "pad") && net != 0 {
                // Items with one net and one island number are one terminal.
                let island = if line.words.len() > 9 { Some(num(line, 9)?) } else { None };
                let mut joined = false;
                if let Some(isl) = island {
                    let mut t = 0;
                    while t < islands.len() {
                        if islands[t] == (net, isl) {
                            b.terminals[t].items.push(b.fixed.len());
                            joined = true;
                        }
                        t += 1;
                    }
                }
                if !joined {
                    islands.push((net, match island { Some(i) => i, None => u64::MAX }));
                    b.terminals.push(Terminal { net, items: vec![b.fixed.len()] });
                }
            }
            b.fixed.push(it);
        } else if is(w, "hole") {
            let hole = Item {
                net: 0,
                layers: DRILL,
                x: num(line, 1)?,
                y: num(line, 2)?,
                hw: 0,
                hh: 0,
                r: num(line, 3)?,
                clr: b.hole_clearance,
            };
            b.fixed.push(hole);
        } else if is(w, "elec") || is(w, "want") || is(w, "price") {
            let n = match b.net_by_name(word(line, 1)?) {
                Some(n) => n as usize,
                None => return Err(err(line, "unknown net")),
            };
            if is(w, "elec") {
                b.nets[n].short = num(line, 2)?.min(90);
                b.nets[n].loud = num(line, 3)?.min(100);
                b.nets[n].soft = num(line, 4)?.min(100);
                b.nets[n].vias = num(line, 5)?;
            } else {
                let mut v = Vec::new();
                let mut l = 0;
                while l < b.layers.len() {
                    v.push(num(line, 2 + l)?);
                    l += 1;
                }
                if is(w, "want") {
                    b.nets[n].want = v;
                } else {
                    b.nets[n].price = v;
                }
            }
        } else if is(w, "height") {
            let mut l = 0;
            while l < b.layers.len() {
                b.height.push(num(line, 1 + l)?.max(1));
                l += 1;
            }
        } else if is(w, "near") {
            let (l, m) = (num(line, 1)? as usize, num(line, 2)? as usize);
            if l >= b.layers.len() || m >= b.layers.len() {
                return Err(err(line, "no such layer"));
            }
            b.near.push((l, m, num(line, 3)?));
        } else if is(w, "hum") {
            let minds = is(word(line, 6)?, "soft");
            b.hums.push((num(line, 1)? as u32, num(line, 2)?, num(line, 3)?, num(line, 4)?, num(line, 5)?, minds, num(line, 7)?));
        } else if is(w, "copper") || is(w, "gaps") || is(w, "fill") {
            // The stackup and the wide pours, for tools/elec.py.
        } else if is(w, "pin") {
            // The name of the pad on the line before.
            let name = string(word(line, 1)?);
            while b.pins.len() + 1 < b.fixed.len() {
                b.pins.push(String::new());
            }
            if b.pins.len() < b.fixed.len() {
                b.pins.push(name);
            }
        } else if is(w, "guard") {
            b.guards.push((num(line, 1)? as u32, num(line, 2)?, num(line, 3)?, num(line, 4)?, num(line, 5)?));
        } else if is(w, "keepout") {
            let mut layers = num(line, 1)? as u32;
            if line.words.len() > 6 && is(&line.words[6], "novia") {
                layers |= VIA;
            }
            b.fixed.push(Item {
                net: 0,
                layers,
                x: num(line, 2)?,
                y: num(line, 3)?,
                hw: num(line, 4)?,
                hh: num(line, 5)?,
                r: 0,
                clr: 0,
            });
        } else {
            return Err(err(line, &format!("unknown line `{}`", string(w))));
        }
    }
    if b.pitch < 2 || b.pitch % 2 != 0 {
        return Err(String::from("board needs an even `pitch` in nm"));
    }
    if b.layers.is_empty() || b.classes.is_empty() {
        return Err(String::from("board needs `layer` and `class` lines"));
    }
    if b.area.x1 <= b.area.x0 || b.area.y1 <= b.area.y0 {
        return Err(String::from("board needs an `area X0 Y0 X1 Y1`"));
    }
    if !grid_given {
        b.grid0 = (b.area.x0, b.area.y0);
    }
    while b.pins.len() < b.fixed.len() {
        b.pins.push(String::new());
    }
    while b.height.len() < b.layers.len() {
        b.height.push(200_000);
    }
    Ok(b)
}
