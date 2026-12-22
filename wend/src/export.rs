//! Routes for KiCad, in its coordinates (nm): `bridge/kicad_bridge.py import` reads this.
//!
//!   wend-routes 1
//!   seg NET_ID LAYER X1 Y1 X2 Y2 WIDTH
//!   via NET_ID X Y DIAMETER DRILL
//!
//! Collinear steps merge into one segment, 45° runs too. Each segment lies inside the items that
//! the checker accepted (a 45° run inside the boxes of its steps), so it keeps the same clearances.

use crate::route::{Router, ROUTED};

impl Router {
    fn kx(&self, x: u64) -> i64 {
        x as i64 + self.b.origin.0
    }

    fn ky(&self, y: u64) -> i64 {
        y as i64 + self.b.origin.1
    }

    pub fn export(&self) -> String {
        let mut s = String::from("wend-routes 1\n");
        let mut n = 1;
        while n < self.nets.len() {
            if self.nets[n].status != ROUTED && self.nets[n].locked.is_empty() {
                n += 1;
                continue;
            }
            let class = self.b.class_of(n as u32);
            let total = self.nets[n].locked.len() + self.nets[n].wires.len();
            let mut w = 0;
            while w < total {
                let wire = if w < self.nets[n].locked.len() { &self.nets[n].locked[w] } else { &self.nets[n].wires[w - self.nets[n].locked.len()] };
                let mut k = 0;
                while k + 1 < wire.len() {
                    let (i, j, l) = self.g.ijl(wire[k] as usize);
                    let (i2, j2, l2) = self.g.ijl(wire[k + 1] as usize);
                    let (x, y) = self.g.center(i, j);
                    if l != l2 {
                        s.push_str(&format!("via {} {} {} {} {}\n", n, self.kx(x), self.ky(y), class.via_d, class.via_drill));
                        k += 1;
                        continue;
                    }
                    let di = i2 as i64 - i as i64;
                    let dj = j2 as i64 - j as i64;
                    let own = self.nets[n].locked.len();
                    let half_at = |k: usize| if w < own { self.b.width(n as u32, l) / 2 } else { self.half_width(n, w - own, k, l) };
                    let mut e = k + 1;
                    while e + 1 < wire.len() {
                        let (a, b, c) = self.g.ijl(wire[e] as usize);
                        let (a2, b2, c2) = self.g.ijl(wire[e + 1] as usize);
                        if c != c2 || c != l || a2 as i64 - a as i64 != di || b2 as i64 - b as i64 != dj || half_at(e) != half_at(k) {
                            break;
                        }
                        e += 1;
                    }
                    let (ie, je, _) = self.g.ijl(wire[e] as usize);
                    let (xe, ye) = self.g.center(ie, je);
                    s.push_str(&format!(
                        "seg {} {} {} {} {} {} {}\n",
                        n, self.b.layers[l].name, self.kx(x), self.ky(y), self.kx(xe), self.ky(ye), 2 * half_at(k)
                    ));
                    k = e;
                }
                w += 1;
            }
            let cells = self.touched(n);
            for &t in &self.nets[n].terms {
                if let Some((l, c)) = self.access[t].stub {
                    let mut used = false;
                    for &d in &cells {
                        if d == c {
                            used = true;
                        }
                    }
                    if used {
                        let pad = self.b.fixed[self.b.terminals[t].items[0]];
                        let (i, j, _) = self.g.ijl(c as usize);
                        let (x, y) = self.g.center(i, j);
                        s.push_str(&format!(
                            "seg {} {} {} {} {} {} {}\n",
                            n, self.b.layers[l].name, self.kx(pad.x), self.ky(pad.y), self.kx(x), self.ky(y), self.stub_width(n as u32, l, &pad)
                        ));
                    }
                }
            }
            n += 1;
        }
        s
    }
}
