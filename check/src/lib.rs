//! The checker, the one part of SwiftRoute that has to be right: it decides whether routed copper keeps
//! its clearances, and whether a certificate of links connects what the router says it connects. The
//! router is a heuristic and is trusted for nothing; only what passes these functions is reported as
//! clean.
//!
//! Geometry. Every piece of copper, hole and keepout is an `Item`: an axis-aligned rectangle of
//! half-size `hw` × `hh` around (`x`, `y`), grown on all sides by `r` (a rounded rectangle, which
//! is a rectangle's Minkowski sum with a disc). Lengths are integer nanometres from the board's
//! corner, so every test here is exact. A straight track along x or y is exactly such an item; a
//! via or a round pad is one with `hw = hh = 0`; a 45° track step is covered by the square between
//! its ends, grown by half the width, which is a superset of the real copper and so errs safe.
//!
//! Two rounded rectangles are apart by at least `c` exactly when, with
//! `dx = max(0, |x₁ - x₂| - hw₁ - hw₂)` and `dy` likewise, `(r₁ + r₂ + c)² ≤ dx² + dy²`.
//!
//! This code was proved to compute its specification. The proofs are kept outside this repository,
//! and hold for this exact code: change it only with care, and see `tests/spec.rs`, which states the
//! specification again and compares.

/// Layer bits 0..=28 are copper layers, top first.
pub const COPPER: u32 = (1 << 29) - 1;
/// Holes (via drills and pad drills) are on this bit, and keep their own clearance between them.
pub const DRILL: u32 = 1 << 29;
/// Vias are also on this bit, so that a keepout on it bans vias but not tracks.
pub const VIA: u32 = 1 << 30;

/// The largest coordinate or size that is checked. Larger ones are refused, so no product
/// overflows: 2^30 nm is about a metre.
pub const LIMIT: u64 = 1 << 30;

#[derive(Clone, Copy)]
pub struct Item {
    /// 0 is a keepout, which conflicts with every routed item that shares a layer.
    pub net: u32,
    pub layers: u32,
    pub x: u64,
    pub y: u64,
    pub hw: u64,
    pub hh: u64,
    pub r: u64,
    /// The item's own clearance. A pair keeps the larger of the two, as KiCad's net classes do.
    pub clr: u64,
}

/// The region that routed copper must stay inside, already shrunk by the edge clearance.
#[derive(Clone, Copy)]
pub struct Area {
    pub x0: u64,
    pub y0: u64,
    pub x1: u64,
    pub y1: u64,
}

/// One step of a connectivity certificate: `to` is reached if `from` is, and they touch.
#[derive(Clone, Copy)]
pub struct Link {
    pub from: u32,
    pub to: u32,
}

pub fn small(v: u64) -> bool
{
    v < LIMIT
}

pub fn bounded(e: &Item) -> bool
{
    small(e.x) && small(e.y) && small(e.hw) && small(e.hh) && small(e.r) && small(e.clr)
}

/// `|a - b|`.
fn gap(a: u64, b: u64) -> u64
{
    if a < b { b - a } else { a - b }
}

/// `a - b`, stopping at 0.
fn above(a: u64, b: u64) -> u64
{
    if a < b { 0 } else { a - b }
}

fn larger(a: u64, b: u64) -> u64
{
    if a < b { b } else { a }
}

/// Whether two items are at least their clearance apart. Both must be `bounded`, or this overflows.
fn apart(e: &Item, f: &Item) -> bool
{
    let dx = above(gap(e.x, f.x), e.hw + f.hw);
    let dy = above(gap(e.y, f.y), e.hh + f.hh);
    let need = e.r + f.r + larger(e.clr, f.clr);
    need * need <= dx * dx + dy * dy
}

/// Whether two items overlap or touch, so that copper flows from one to the other. Both must be
/// `bounded`, or this overflows.
fn meet(e: &Item, f: &Item) -> bool
{
    let dx = above(gap(e.x, f.x), e.hw + f.hw);
    let dy = above(gap(e.y, f.y), e.hh + f.hh);
    let reach = e.r + f.r;
    dx * dx + dy * dy <= reach * reach
}

/// Whether `e` and `f` may sit where they are. Items on no common layer never clash. Two holes
/// always keep the hole clearance, even on one net. Otherwise items of one net may touch.
pub fn fine(e: &Item, f: &Item) -> bool
{
    if e.layers & f.layers == 0 {
        return true;
    }
    if e.layers & DRILL == 0 || f.layers & DRILL == 0 {
        if e.net == f.net {
            return true;
        }
    }
    if !bounded(e) || !bounded(f) {
        return false;
    }
    apart(e, f)
}

/// Whether `e` keeps clear of all of `others`.
pub fn fine_all(e: &Item, others: &[Item]) -> bool
{
    for f in others {
        if !fine(e, f) {
            return false;
        }
    }
    true
}

/// Whether `e` lies inside the area. A routed item must also belong to a net.
pub fn placed(area: &Area, e: &Item) -> bool
{
    if e.net == 0 || !bounded(e) || !small(area.x0) || !small(area.y0) || !small(area.x1) || !small(area.y1) {
        return false;
    }
    let wx = e.hw + e.r;
    let wy = e.hh + e.r;
    area.x0 + wx <= e.x && e.x + wx <= area.x1 && area.y0 + wy <= e.y && e.y + wy <= area.y1
}

/// The verdict on clearance: every routed item is placed, keeps clear of every fixed item, and of
/// every other routed item.
pub fn clean(area: &Area, fixed: &[Item], routed: &[Item]) -> bool
{
    let mut rest = routed;
    while let Some((e, tail)) = rest.split_first() {
        if !placed(area, e) || !fine_all(e, fixed) || !fine_all(e, tail) {
            return false;
        }
        rest = tail;
    }
    true
}

/// Whether two items are of one net and their copper meets on a common copper layer.
pub fn touch(e: &Item, f: &Item) -> bool
{
    if e.net != f.net || e.layers & f.layers & COPPER == 0 {
        return false;
    }
    if !bounded(e) || !bounded(f) {
        return false;
    }
    meet(e, f)
}

/// Follows the links in order from the roots. Item `i` is marked only if a chain of touching
/// items leads to it from a root, so a mark is a proof of connection that the router can't forge.
pub fn reach(items: &[Item], roots: &[u32], links: &[Link]) -> Vec<bool>
{
    let n = items.len();
    let mut reached = vec![false; n];
    let mut k = 0;
    while k < roots.len() {
        let r = roots[k] as usize;
        if r < n {
            reached[r] = true;
        }
        k += 1;
    }
    for link in links {
        let a = link.from as usize;
        let b = link.to as usize;
        if a < n && b < n && reached[a] && touch(&items[a], &items[b]) {
            reached[b] = true;
        }
    }
    reached
}

/// Whether every root names an item and no two roots are of one net. With this, a net is
/// connected when all of its terminals are reached: each is chained to the one root of its net.
pub fn lone(items: &[Item], roots: &[u32]) -> bool
{
    let mut rest = roots;
    while let Some((&r, tail)) = rest.split_first() {
        if (r as usize) >= items.len() {
            return false;
        }
        let net = items[r as usize].net;
        for &s in tail {
            if (s as usize) < items.len() && items[s as usize].net == net {
                return false;
            }
        }
        rest = tail;
    }
    true
}
