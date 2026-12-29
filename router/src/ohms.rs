//! Track widths for an impedance, from the board's cross-section.
//!
//! A track's impedance is 1 / (c sqrt(C C0)): C is its capacitance per length to the copper around it, C0 the
//! same with air for all insulation. Both follow from the electric field in a cut across the track, which is
//! solved here on a grid (finite volumes, conjugate gradients). So one method covers a plane on one side or on
//! both, at any distance, mixed insulation, solder mask, ground poured beside the track, and pairs. Only
//! + - * / and square roots are used: the same board gives the same widths everywhere.

/// The board's layers from the top down. Lengths in mm.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stack {
    pub names: Vec<String>,
    pub copper: Vec<f64>,
    /// Insulation between each two layers, and its permittivity.
    pub gaps: Vec<f64>,
    pub er: Vec<f64>,
    /// Solder mask: thickness and permittivity.
    pub mask: (f64, f64),
    /// Layers that a plane covers.
    pub planes: Vec<usize>,
    /// Ground poured around the tracks of a layer: (layer, distance).
    pub beside: Vec<(usize, f64)>,
}

/// The cut across a track, or across one track of a pair.
#[derive(Clone, Debug)]
struct Cut {
    copper: f64,
    /// Insulation from the track down and up: (thickness, permittivity); and whether a plane follows.
    down: (Vec<(f64, f64)>, bool),
    up: (Vec<(f64, f64)>, bool),
    mask: (f64, f64),
    /// Between the tracks of a pair.
    gap: Option<f64>,
    beside: Option<f64>,
}

const ETA0: f64 = 376.730313668;
/// How fine the grid is at the copper's edges, and how fast it widens away from them.
const FINE: f64 = 48.0;
const GROW: f64 = 1.15;
/// No track is made wider or thinner than this, in mm.
const WIDTHS: (f64, f64) = (0.03, 5.0);

/// Lines through each of `at`, close together at those marked fine and wider with the distance from them.
fn lines(at: &[(f64, bool)], fine: f64) -> Vec<f64> {
    let step = |x: f64| fine + (GROW - 1.0) * at.iter().filter(|p| p.1).map(|p| (p.0 - x).abs()).fold(f64::MAX, f64::min);
    let mut out = vec![at[0].0];
    for p in at.windows(2) {
        let (a, b) = (p[0].0, p[1].0);
        let long = b - a;
        let (mut left, mut right) = (step(a), step(b));
        let (mut near, mut far, mut sum) = (Vec::new(), Vec::new(), 0.0);
        while sum < long {
            if left <= right {
                near.push(left);
                sum += left;
                left *= GROW;
            } else {
                far.push(right);
                sum += right;
                right *= GROW;
            }
        }
        far.reverse();
        near.extend(far);
        let mut x = a;
        for d in &near[..near.len() - 1] {
            x += d * long / sum;
            out.push(x);
        }
        out.push(b);
    }
    out
}

impl Cut {
    /// Impedance of the track at a width; of a pair, between its two tracks.
    fn ohms(&self, w: f64) -> f64 {
        let t = self.copper;
        let sum = |v: &Vec<(f64, f64)>| v.iter().map(|s| s.0).sum::<f64>();
        let (low, high) = (sum(&self.down.0), sum(&self.up.0));
        let open = self.up.0.is_empty();
        // Half of the cut is enough: a single track is its own mirror image, and the middle of a pair is at 0 V.
        let (x0, x1) = match self.gap {
            Some(g) => (g / 2.0, g / 2.0 + w),
            None => (0.0, w / 2.0),
        };
        let away = 12.0 * (low.max(high) + w + t);
        let m = if open { self.mask.0 } else { 0.0 };
        let sorted = |mut v: Vec<(f64, bool)>| {
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v.dedup_by(|b, a| {
                let same = b.0 - a.0 < 1e-7;
                a.1 |= same && b.1;
                same
            });
            v
        };
        let mut xs = vec![(0.0, false), (x1, true), (x1 + away, false)];
        if x0 > 0.0 {
            xs.push((x0, true));
            if m > 0.0 && m < x0 {
                xs.push((x0 - m, false));
            }
        }
        if m > 0.0 {
            xs.push((x1 + m, false));
        }
        if let Some(g) = self.beside {
            xs.push((x1 + g, true));
        }
        let mut zs = vec![(0.0, true), (t, true)];
        if m > 0.0 {
            zs.extend([(m, false), (t + m, false)]);
        }
        let mut z = 0.0;
        for s in &self.down.0 {
            z -= s.0;
            zs.push((z, false));
        }
        if !self.down.1 {
            zs.push((z - away, false));
        }
        z = t;
        for s in &self.up.0 {
            z += s.0;
            zs.push((z, false));
        }
        if !self.up.1 {
            zs.push((z + away, false));
        }
        let near = self.down.0.iter().chain(&self.up.0).map(|s| s.0).fold(w, f64::min).min(self.gap.unwrap_or(w)).min(self.beside.unwrap_or(w));
        let fine = (near / FINE).min(t / FINE * 6.0);
        let (xs, zs) = (lines(&sorted(xs), fine), lines(&sorted(zs), fine));
        let er = |x: f64, z: f64| -> f64 {
            let through = |v: &Vec<(f64, f64)>, depth: f64| {
                let mut d = 0.0;
                v.iter().find(|s| {
                    d += s.0;
                    depth < d
                }).map_or(1.0, |s| s.1)
            };
            if z < 0.0 {
                through(&self.down.0, -z)
            } else if open {
                let over = x > x0 - m && x < x1 + m && z < t + m;
                if m > 0.0 && (over || z < m) { self.mask.1 } else { 1.0 }
            } else if z < t {
                // Resin of both sides flows in beside the track.
                (self.down.0.first().map_or(1.0, |s| s.1) + self.up.0[0].1) / 2.0
            } else {
                through(&self.up.0, z - t)
            }
        };
        let eps = 1e-9;
        let volts = |x: f64, z: f64| -> Option<f64> {
            let level = z > -eps && z < t + eps;
            if level && x > x0 - eps && x < x1 + eps {
                Some(1.0)
            } else if level && self.beside.is_some_and(|g| x > x1 + g - eps) || x > xs[xs.len() - 1] - eps || self.gap.is_some() && x < eps {
                Some(0.0)
            } else {
                (z < zs[0] + eps || z > zs[zs.len() - 1] - eps).then_some(0.0)
            }
        };
        let filled = energy(&xs, &zs, &er, &volts);
        let empty = energy(&xs, &zs, &|_, _| 1.0, &volts);
        let half = ETA0 / (filled * empty).sqrt();
        if self.gap.is_some() { 2.0 * half } else { half / 2.0 }
    }

    /// The width for an impedance, to a thousandth of a mm; the nearest there is if it is out of reach.
    fn width(&self, ohms: f64) -> f64 {
        solve(ohms, WIDTHS, &|w| self.ohms(w))
    }

    /// The same for a pair laid on a grid, where the middles of its tracks are a whole number of `pitch` apart:
    /// the width, and the gap that this leaves, at least the one asked for.
    fn on_grid(&self, ohms: f64, pitch: f64) -> (f64, f64) {
        let least = self.gap.unwrap_or(0.0);
        let mut apart = ((self.width(ohms) + least) / pitch - 1e-6).ceil() * pitch;
        loop {
            // As wide as the gap allows; if that is still too thin for so few ohms, one step further apart.
            let most = (apart - least).min(WIDTHS.1);
            let at = |w: f64| Cut { gap: Some(apart - w), ..self.clone() }.ohms(w);
            if most <= WIDTHS.0 || most < WIDTHS.1 && at(most) > ohms * 1.002 {
                apart += pitch;
                continue;
            }
            let w = solve(ohms, (WIDTHS.0, most), &at);
            return (w, apart - w);
        }
    }
}

/// Where the impedance `of` a width falls to `ohms`.
fn solve(ohms: f64, (least, most): (f64, f64), of: &dyn Fn(f64) -> f64) -> f64 {
    // The width lies between these; a limit itself is only looked at when the search runs into it.
    let (mut lo, mut hi) = (least, most);
    let mut w = 0.25f64.clamp(least, most);
    let mut last: Option<(f64, f64)> = None;
    for _ in 0..60 {
        let z = of(w);
        if (z / ohms - 1.0).abs() < 2e-4 || z < ohms && w <= least || z > ohms && w >= most || hi - lo < 1e-4 {
            break;
        }
        if z > ohms { lo = w } else { hi = w }
        // 1 / impedance is close to a straight line in the width; at first take it as its square root.
        let next = match last {
            Some((v, y)) if y != z => w + (1.0 / ohms - 1.0 / z) * (w - v) / (1.0 / z - 1.0 / y),
            _ => w * (z / ohms) * (z / ohms),
        };
        last = Some((w, z));
        w = if next > lo && next < hi {
            next
        } else if next >= most && hi >= most {
            most
        } else if next <= least && lo <= least {
            least
        } else {
            (lo * hi).sqrt()
        };
    }
    (w * 1000.0).round() / 1000.0
}

/// Twice the field's energy at 1 V, over the permittivity of air: the capacitance of what is at 1 V.
fn energy(xs: &[f64], zs: &[f64], er: &dyn Fn(f64, f64) -> f64, volts: &dyn Fn(f64, f64) -> Option<f64>) -> f64 {
    let (nx, nz) = (xs.len(), zs.len());
    let n = nx * nz;
    // What joins each point to the next one across, and to the next one up.
    let (mut kx, mut kz) = (vec![0.0; n], vec![0.0; n]);
    for j in 0..nz - 1 {
        for i in 0..nx - 1 {
            let (dx, dz) = (xs[i + 1] - xs[i], zs[j + 1] - zs[j]);
            let e = er((xs[i] + xs[i + 1]) / 2.0, (zs[j] + zs[j + 1]) / 2.0) / 2.0;
            let k = j * nx + i;
            kx[k] += e * dz / dx;
            kx[k + nx] += e * dz / dx;
            kz[k] += e * dx / dz;
            kz[k + 1] += e * dx / dz;
        }
    }
    let mut v = vec![0.0; n];
    let mut free = vec![false; n];
    for k in 0..n {
        match volts(xs[k % nx], zs[k / nx]) {
            Some(x) => v[k] = x,
            None => free[k] = true,
        }
    }
    // How much flows out of each free point.
    let flow = |v: &Vec<f64>, out: &mut Vec<f64>| {
        out.iter_mut().for_each(|x| *x = 0.0);
        for k in 0..n {
            for (g, q) in [(kx[k], k + 1), (kz[k], k + nx)] {
                if g > 0.0 {
                    let f = g * (v[k] - v[q]);
                    out[k] += f;
                    out[q] -= f;
                }
            }
        }
        (0..n).filter(|k| !free[*k]).for_each(|k| out[k] = 0.0);
    };
    // Incomplete Cholesky, which on such a grid is one number per point.
    let mut diag = vec![1.0; n];
    for k in (0..n).filter(|k| free[*k]) {
        let mut d = kx[k] + kz[k];
        if k >= 1 {
            d += kx[k - 1] - if free[k - 1] { kx[k - 1] * kx[k - 1] / diag[k - 1] } else { 0.0 };
        }
        if k >= nx {
            d += kz[k - nx] - if free[k - nx] { kz[k - nx] * kz[k - nx] / diag[k - nx] } else { 0.0 };
        }
        diag[k] = d;
    }
    let soften = |r: &Vec<f64>, z: &mut Vec<f64>| {
        for k in 0..n {
            z[k] = 0.0;
            if free[k] {
                let mut s = r[k];
                if k >= 1 {
                    s += kx[k - 1] * z[k - 1];
                }
                if k >= nx {
                    s += kz[k - nx] * z[k - nx];
                }
                z[k] = s / diag[k];
            }
        }
        for k in (0..n).rev().filter(|k| free[*k]) {
            let mut s = 0.0;
            if k + 1 < n {
                s += kx[k] * z[k + 1];
            }
            if k + nx < n {
                s += kz[k] * z[k + nx];
            }
            z[k] += s / diag[k];
        }
    };
    let dot = |a: &Vec<f64>, b: &Vec<f64>| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let (mut r, mut z, mut q) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    flow(&v, &mut r);
    r.iter_mut().for_each(|x| *x = -*x);
    soften(&r, &mut z);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    let goal = rz * 1e-12;
    for _ in 0..2000 {
        if rz <= goal {
            break;
        }
        flow(&p, &mut q);
        let a = rz / dot(&p, &q);
        for k in 0..n {
            v[k] += a * p[k];
            r[k] -= a * q[k];
        }
        soften(&r, &mut z);
        let next = dot(&r, &z);
        for k in 0..n {
            p[k] = z[k] + next / rz * p[k];
        }
        rz = next;
    }
    (0..n).map(|k| {
        let mut s = 0.0;
        if kx[k] > 0.0 {
            s += kx[k] * (v[k] - v[k + 1]) * (v[k] - v[k + 1]);
        }
        if kz[k] > 0.0 {
            s += kz[k] * (v[k] - v[k + nx]) * (v[k] - v[k + nx]);
        }
        s
    }).sum()
}

impl Stack {
    /// The cut on a layer; nothing if no plane lies above or below it, since it then has no impedance to speak of.
    fn cut(&self, l: usize, gap: Option<f64>) -> Option<Cut> {
        let nl = self.copper.len();
        // The insulation up to the next plane, or to the outside. Copper layers in between count as insulation.
        let side = |step: i64| {
            let (mut v, mut k) = (Vec::new(), l as i64);
            loop {
                let g = if step > 0 { k } else { k - 1 };
                k += step;
                if k < 0 || k >= nl as i64 {
                    return (v, false);
                }
                v.push((self.gaps[g as usize], self.er[g as usize]));
                if self.planes.contains(&(k as usize)) {
                    return (v, true);
                }
                v.push((self.copper[k as usize], self.er[g as usize]));
            }
        };
        let (mut down, mut up) = (side(1), side(-1));
        if !down.1 && !up.1 {
            return None;
        }
        // An outer layer always looks up into the air.
        if down.0.is_empty() {
            std::mem::swap(&mut down, &mut up);
        }
        let beside = self.beside.iter().find(|b| b.0 == l).map(|b| b.1);
        Some(Cut { copper: self.copper[l], down, up, mask: self.mask, gap, beside })
    }

    /// Impedance of a track on layer `l`, or of a pair with `gap` between its tracks.
    pub fn ohms(&self, l: usize, width: f64, gap: Option<f64>) -> Option<f64> {
        self.cut(l, gap).map(|c| c.ohms(width.clamp(WIDTHS.0, WIDTHS.1)))
    }

    /// Width and gap of a pair on each layer, for a grid of `pitch` mm; the gap is at least `gap`.
    pub fn pair_on_grid(&self, ohms: f64, gap: f64, pitch: f64) -> Vec<Option<(f64, f64)>> {
        self.each(Some(gap), &|c| c.on_grid(ohms, pitch))
    }

    /// The width that gives `ohms` on each layer; nothing where no plane is near, or on a plane.
    pub fn widths(&self, ohms: f64, gap: Option<f64>) -> Vec<Option<f64>> {
        self.each(gap, &|c| c.width(ohms))
    }

    fn each<T: Copy>(&self, gap: Option<f64>, find: &dyn Fn(&Cut) -> T) -> Vec<Option<T>> {
        let cuts: Vec<Option<Cut>> = (0..self.copper.len()).map(|l| self.cut(l, gap)).collect();
        let mut out: Vec<Option<T>> = Vec::new();
        for (l, c) in cuts.iter().enumerate() {
            // The two outsides of a board are mostly alike.
            let same = (0..l).find(|m| c.is_some() && format!("{:?}", cuts[*m]) == format!("{:?}", c));
            out.push(match same {
                Some(m) => out[m],
                None => c.as_ref().map(find),
            });
        }
        out
    }
}

/// Parts a query: `50`, `90/0.15` (a pair and its gap), or a width instead of ohms on a layer, `0.2@F.Cu`.
fn query(q: &str) -> Option<(f64, Option<f64>, Option<&str>)> {
    let (what, layer) = match q.split_once('@') {
        Some((a, l)) => (a, Some(l)),
        None => (q, None),
    };
    let (v, gap) = match what.split_once('/') {
        Some((v, g)) => (v, Some(g.parse::<f64>().ok().filter(|g| *g > 0.0 && *g < 100.0)?)),
        None => (what, None),
    };
    let v = v.parse::<f64>().ok().filter(|v| *v > 0.0 && *v < 1e4)?;
    Some((v, gap, layer))
}

impl Stack {
    /// From the lines of a board file: `layer`, `copper` and `gaps`, and `#er`, `#mask`, `#plane` and `#beside`,
    /// which are comments to programs that don't know them. Planes are taken from `fill` if not named.
    pub fn read(text: &str) -> Result<Stack, String> {
        let mut s = Stack { mask: (0.01, 3.3), ..Stack::default() };
        let mut other = Vec::new();
        for line in text.lines() {
            let w: Vec<&str> = line.split_whitespace().collect();
            let Some(key) = w.first() else { continue };
            if !["layer", "copper", "gaps", "fill", "#er", "#mask", "#plane", "#beside"].contains(key) {
                continue;
            }
            let bad = || format!("can't read `{}`", line);
            let all = || w[1..].iter().map(|v| v.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)).collect::<Option<Vec<f64>>>().ok_or_else(bad);
            let at = |k: usize| w.get(k).and_then(|n| s.names.iter().position(|x| x == n)).ok_or_else(bad);
            match *key {
                "layer" => {
                    if w.get(3) == Some(&"plane") {
                        other.push(s.names.len());
                    }
                    s.names.push(w.get(1).ok_or_else(bad)?.to_string());
                }
                "copper" => s.copper = all()?.iter().map(|v| v / 1e6).collect(),
                "gaps" => s.gaps = all()?.iter().map(|v| v / 1e6).collect(),
                "#er" => s.er = all()?,
                "#mask" => s.mask = match all()?.as_slice() {
                    [t, e] => (t / 1e6, e.max(1.0)),
                    _ => return Err(bad()),
                },
                "#plane" => {
                    let l = at(1)?;
                    s.planes.push(l);
                }
                "#beside" => {
                    let d = w.get(2).and_then(|v| v.parse::<f64>().ok()).filter(|d| *d > 0.0).ok_or_else(bad)?;
                    let l = at(1)?;
                    s.beside.push((l, d / 1e6));
                }
                _ => {
                    let l = at(2)?;
                    other.push(l);
                }
            }
        }
        let nl = s.names.len();
        if s.planes.is_empty() {
            s.planes = other;
        }
        if s.copper.is_empty() {
            s.copper = (0..nl).map(|k| if k == 0 || k + 1 == nl { 0.035 } else { 0.0175 }).collect();
        }
        if s.gaps.is_empty() {
            s.gaps = if nl == 4 { vec![0.2104, 1.065, 0.2104] } else { vec![1.5 / (nl.max(2) - 1) as f64; nl.max(1) - 1] };
        }
        if s.er.is_empty() {
            s.er = vec![4.4; s.gaps.len()];
        }
        if nl == 0 || s.copper.len() != nl || s.gaps.len() + 1 != nl || s.er.len() + 1 != nl || s.copper.iter().chain(&s.gaps).any(|v| *v < 1e-4) || s.er.iter().any(|e| *e < 1.0) {
            return Err(String::from("the layer stack needs a copper thickness per layer, and a gap and a permittivity (1 or more) between each two"));
        }
        Ok(s)
    }

    /// Answers one query with a line per layer.
    pub fn answer(&self, q: &str) -> Result<String, String> {
        if let Some((pair, pitch)) = q.split_once('~') {
            let (Some((z, Some(g), None)), Some(p)) = (query(pair), pitch.parse::<f64>().ok().filter(|p| *p >= 0.001 && *p < 10.0)) else {
                return Err(format!("`{}`: a pair on a grid is asked for as OHMS/GAP~PITCH, 90/0.15~0.1", q));
            };
            return Ok(self.pair_on_grid(z, g, p).iter().zip(&self.names).map(|(w, n)| match w {
                Some((w, g)) => format!("{} {} {:.3} mm, {:.3} apart\n", q, n, w, g),
                None => format!("{} {} - no plane above or below\n", q, n),
            }).collect());
        }
        let (v, gap, layer) = query(q).ok_or_else(|| format!("`{}`: ask for ohms (50), for a pair with its gap in mm (90/0.15), or what a width gives (0.2@LAYER, 0.2/0.15@LAYER)", q))?;
        if let Some(l) = layer {
            let k = self.names.iter().position(|n| n == l).ok_or_else(|| format!("there is no layer `{}`; the board has {}", l, self.names.join(", ")))?;
            return Ok(format!("{} {}\n", q, self.ohms(k, v, gap).map_or(String::from("- no plane above or below"), |z| format!("{:.1} ohm", z))));
        }
        Ok(self.widths(v, gap).iter().zip(&self.names).map(|(w, n)| match w {
            Some(w) if *w <= WIDTHS.0 || *w >= WIDTHS.1 => format!("{} {} {:.3} mm, the {} it goes\n", q, n, w, if *w <= WIDTHS.0 { "thinnest" } else { "widest" }),
            Some(w) => format!("{} {} {:.3} mm\n", q, n, w),
            None => format!("{} {} - no plane above or below\n", q, n),
        }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn cut(h: f64, er: f64, t: f64) -> Cut {
        Cut { copper: t, down: (vec![(h, er)], true), up: (Vec::new(), false), mask: (0.0, 1.0), gap: None, beside: None }
    }

    fn within(what: &str, got: f64, want: f64, percent: f64) {
        let off = 100.0 * (got / want - 1.0);
        println!("{}: {:.2}, should be {:.2} ({:+.2}%)", what, got, want, off);
        assert!(off.abs() <= percent, "{}: {} instead of {}", what, got, want);
    }

    /// K(k') / K(k), complete elliptic integrals, by the arithmetic-geometric mean.
    fn ratio(k: f64) -> f64 {
        let agm = |mut a: f64, mut b: f64| {
            for _ in 0..40 {
                (a, b) = ((a + b) / 2.0, (a * b).sqrt());
            }
            a
        };
        agm(1.0, (1.0 - k * k).sqrt()) / agm(1.0, k)
    }

    /// Between two planes there are exact answers for copper without thickness (Cohn).
    #[test]
    fn stripline() {
        for (w, er) in [(0.1, 4.2), (0.3, 4.2), (1.0, 3.0)] {
            let t = 0.0004;
            let mut c = Cut { copper: t, down: (vec![(0.3, er)], true), up: (vec![(0.3, er)], true), mask: (0.0, 1.0), gap: None, beside: None };
            let b = 0.6 + t;
            within("single", c.ohms(w), 30.0 * PI / er.sqrt() * ratio((PI * w / 2.0 / b).tanh()), 1.0);
            for s in [0.1, 0.4] {
                c.gap = Some(s);
                let k = (PI * w / 2.0 / b).tanh() / (PI * (w + s) / 2.0 / b).tanh();
                within("pair", c.ohms(w), 60.0 * PI / er.sqrt() * ratio(k), 1.5);
            }
        }
    }

    /// Over one plane: the formula of Hammerstad and Jensen, good to 0.2% for copper without thickness.
    #[test]
    fn microstrip() {
        for (w, h, er) in [(0.1f64, 0.2f64, 4.4f64), (0.36, 0.2, 4.4), (2.9, 1.5, 4.5), (1.0, 0.2, 3.0)] {
            let u: f64 = w / h;
            let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / u).powf(0.7528)).exp();
            let a = 1.0 + ((u.powi(4) + (u / 52.0).powi(2)) / (u.powi(4) + 0.432)).ln() / 49.0 + (1.0 + (u / 18.1).powi(3)).ln() / 18.7;
            let e = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u).powf(-a * 0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053));
            let z = ETA0 / 2.0 / PI * (f / u + (1.0 + 4.0 / u / u).sqrt()).ln() / e.sqrt();
            within("microstrip", cut(h, er, 0.0002).ohms(w), z, 1.0);
        }
    }

    /// Thick copper, solder mask and pairs, against another program's field solutions: the reference values in
    /// the tests of KiCadRoutingTools (376728b).
    #[test]
    fn against_another_solver() {
        // Width, gap (0: a single track), height, copper, permittivity, mask, its permittivity; ohms.
        for (w, s, h, t, er, m, em, z) in [
            (0.18, 0.0, 0.0994, 0.035, 4.1, 0.0, 1.0, 49.25),
            (0.35, 0.0, 0.20, 0.035, 4.3, 0.0, 1.0, 50.68),
            (0.15, 0.0, 0.20, 0.018, 4.3, 0.0, 1.0, 77.69),
            (2.90, 0.0, 1.51, 0.035, 4.5, 0.0, 1.0, 48.87),
            (0.30, 0.0, 0.10, 0.070, 3.6, 0.0, 1.0, 37.52),
            (0.18, 0.0, 0.0994, 0.035, 4.1, 0.025, 3.8, 46.46),
            (0.35, 0.0, 0.20, 0.035, 4.3, 0.010, 3.3, 49.84),
            (0.50, 0.0, 1.51, 0.035, 4.5, 0.025, 3.8, 104.10),
            (0.15, 0.10, 0.0994, 0.035, 4.1, 0.0, 1.0, 87.74),
            (0.20, 0.20, 0.20, 0.035, 4.3, 0.0, 1.0, 109.78),
            (1.133, 0.15, 1.51, 0.035, 4.5, 0.0, 1.0, 76.47),
            (0.15, 0.15, 0.0994, 0.035, 4.1, 0.025, 3.8, 86.83),
            (0.12, 0.10, 0.10, 0.018, 3.8, 0.015, 3.3, 99.44),
            (0.25, 0.15, 0.12, 0.050, 4.2, 0.012, 4.0, 73.22),
        ] {
            let c = Cut { mask: (m, em), gap: (s > 0.0).then_some(s), ..cut(h, er, t) };
            within(&format!("w {} gap {} h {} mask {}", w, s, h, m), c.ohms(w), z, 1.0);
        }
    }

    #[test]
    fn widths_and_references() {
        let s = Stack { names: Vec::new(), copper: vec![0.035, 0.0152, 0.0152, 0.035], gaps: vec![0.2104, 1.065, 0.2104], er: vec![4.4, 4.6, 4.4], mask: (0.01, 3.3), planes: vec![1], beside: Vec::new() };
        let w = s.widths(50.0, None);
        within("back to ohms", s.ohms(0, w[0].unwrap(), None).unwrap(), 50.0, 0.2);
        // The bottom layer is far from the only plane, so it needs a far wider track than the top.
        assert!(w[3].unwrap() > 4.0 * w[0].unwrap());
        // On a grid the gap comes out wider than asked, and the width makes up for it.
        let (w, g) = s.pair_on_grid(90.0, 0.15, 0.1)[0].unwrap();
        assert!(g >= 0.15 && g < 0.26 && ((w + g) * 10.0 - ((w + g) * 10.0).round()).abs() < 1e-6, "{} {}", w, g);
        within("pair on a grid", s.ohms(0, w, Some(g)).unwrap(), 90.0, 0.3);
        // Ground beside the track, mask over it and a partner next to it each lower the impedance.
        let z = s.ohms(0, 0.3, None).unwrap();
        assert!(Stack { beside: vec![(0, 0.15)], ..s.clone() }.ohms(0, 0.3, None).unwrap() < z);
        assert!(Stack { mask: (0.0, 1.0), ..s.clone() }.ohms(0, 0.3, None).unwrap() > z);
        assert!(s.ohms(0, 0.3, Some(0.15)).unwrap() < 2.0 * z);
        within("far apart, a pair is two tracks", s.ohms(0, 0.3, Some(4.0)).unwrap(), 2.0 * z, 0.5);
        assert_eq!(Stack { planes: Vec::new(), ..s }.widths(50.0, None), vec![None; 4]);
    }

    #[test]
    fn board_lines_and_queries() {
        let text = "layer F.Cu h\nlayer In1.Cu v plane\nlayer B.Cu h\ncopper 35000 17500 35000\ngaps 200000 1200000\n#er 4.3 4.6\n#mask 10000 3.3\n#beside F.Cu 200000\n";
        let s = Stack::read(text).unwrap();
        assert_eq!((s.planes.clone(), s.beside.clone(), s.gaps.clone()), (vec![1], vec![(0, 0.2)], vec![0.2, 1.2]));
        assert_eq!(s.answer("50").unwrap().lines().count(), 3);
        assert!(s.answer("0.3/0.2@F.Cu").unwrap().ends_with(" ohm\n"));
        for q in ["", "x", "-50", "90/", "90/0", "50@Nowhere", "NaN"] {
            assert!(s.answer(q).is_err(), "{}", q);
        }
        assert!(Stack::read("layer A h\nlayer B h\ngaps 1 2\n").is_err());
    }
}
