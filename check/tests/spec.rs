//! The checker's specification, written a second time in the plainest way (wide signed integers, no
//! early exits, a search instead of a certificate), and compared with the checker on a great many
//! random and borderline inputs. If a change to `src/lib.rs` fails here, the change is wrong.

use swiftroute_check::*;

mod spec {
    use super::*;

    fn gap(a: u64, b: u64, half: u64) -> i128 {
        ((a as i128 - b as i128).abs() - half as i128).max(0)
    }

    fn distance_squared(e: &Item, f: &Item) -> i128 {
        gap(e.x, f.x, e.hw + f.hw).pow(2) + gap(e.y, f.y, e.hh + f.hh).pow(2)
    }

    pub fn bounded(e: &Item) -> bool {
        [e.x, e.y, e.hw, e.hh, e.r, e.clr].iter().all(|v| *v < 1 << 30)
    }

    pub fn fine(e: &Item, f: &Item) -> bool {
        let shares = e.layers & f.layers != 0;
        let both_holes = e.layers & DRILL != 0 && f.layers & DRILL != 0;
        let need = (e.r + f.r + e.clr.max(f.clr)) as i128;
        !shares
            || (!both_holes && e.net == f.net)
            || (bounded(e) && bounded(f) && distance_squared(e, f) >= need * need)
    }

    pub fn touch(e: &Item, f: &Item) -> bool {
        let reach = (e.r + f.r) as i128;
        e.net == f.net
            && (0..29).any(|l| e.layers >> l & 1 == 1 && f.layers >> l & 1 == 1)
            && bounded(e)
            && bounded(f)
            && distance_squared(e, f) <= reach * reach
    }

    pub fn placed(a: &Area, e: &Item) -> bool {
        let (x, y) = (e.x as i128, e.y as i128);
        let (wx, wy) = ((e.hw + e.r) as i128, (e.hh + e.r) as i128);
        e.net != 0
            && bounded(e)
            && [a.x0, a.y0, a.x1, a.y1].iter().all(|v| *v < 1 << 30)
            && x - wx >= a.x0 as i128
            && x + wx <= a.x1 as i128
            && y - wy >= a.y0 as i128
            && y + wy <= a.y1 as i128
    }

    pub fn clean(a: &Area, fixed: &[Item], routed: &[Item]) -> bool {
        routed.iter().enumerate().all(|(i, e)| {
            placed(a, e)
                && fixed.iter().all(|f| fine(e, f))
                && routed.iter().enumerate().all(|(j, f)| i >= j || fine(e, f))
        })
    }

    /// Every item that a chain of touching items leads to from a root.
    pub fn reachable(items: &[Item], roots: &[u32]) -> Vec<bool> {
        let mut seen = vec![false; items.len()];
        let mut todo: Vec<usize> = roots.iter().map(|r| *r as usize).filter(|r| *r < items.len()).collect();
        while let Some(i) = todo.pop() {
            if !seen[i] {
                seen[i] = true;
                todo.extend((0..items.len()).filter(|j| touch(&items[i], &items[*j])));
            }
        }
        seen
    }

    pub fn lone(items: &[Item], roots: &[u32]) -> bool {
        roots.iter().all(|r| (*r as usize) < items.len())
            && (0..roots.len()).all(|i| (0..i).all(|j| items[roots[i] as usize].net != items[roots[j] as usize].net))
    }
}

/// xorshift64*: the same numbers on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// Mostly small numbers, so that items meet, graze and just miss; now and then one at a limit.
    fn length(&mut self, n: u64) -> u64 {
        match self.below(400) {
            0 => LIMIT - 1,
            1 => LIMIT,
            2 => u32::MAX as u64,
            _ => self.below(n),
        }
    }

    fn item(&mut self, room: u64) -> Item {
        let layers = match self.below(8) {
            0 => COPPER | VIA,
            1 => DRILL,
            2 => DRILL | COPPER,
            3 => VIA,
            4 => 0,
            _ => 1 << self.below(3),
        };
        Item {
            net: self.below(4) as u32,
            layers,
            x: self.length(room),
            y: self.length(room),
            hw: self.length(6),
            hh: self.length(6),
            r: self.length(6),
            clr: self.length(5),
        }
    }

    fn items(&mut self, most: u64, room: u64) -> Vec<Item> {
        (0..self.below(most + 1)).map(|_| self.item(room)).collect()
    }
}

#[test]
fn pairs_match_the_specification() {
    let mut rng = Rng(1);
    let (mut fines, mut touches) = (0, 0);
    let n = 2_000_000;
    for _ in 0..n {
        let (e, f) = (rng.item(30), rng.item(30));
        assert_eq!(bounded(&e), spec::bounded(&e));
        assert_eq!(fine(&e, &f), spec::fine(&e, &f));
        assert_eq!(fine(&e, &f), fine(&f, &e), "the order of a pair must not matter");
        assert_eq!(touch(&e, &f), spec::touch(&e, &f));
        fines += fine(&e, &f) as u32;
        touches += touch(&e, &f) as u32;
    }
    // Both answers must come up often, or the comparison says little.
    assert!(fines > n / 20 && fines < n - n / 20, "{fines} fine of {n}");
    assert!(touches > n / 100, "{touches} touch of {n}");
}

#[test]
fn largest_sizes_do_not_overflow() {
    let m = LIMIT - 1;
    let v = [0, 1, m - 1, m, LIMIT, u64::MAX >> 2];
    let mut rng = Rng(2);
    for _ in 0..500_000 {
        let mut pick = || v[rng.below(6) as usize];
        let e = Item { net: 1, layers: 1, x: pick(), y: pick(), hw: pick(), hh: pick(), r: pick(), clr: pick() };
        let f = Item { net: 2, layers: 1, x: pick(), y: pick(), hw: pick(), hh: pick(), r: pick(), clr: pick() };
        let g = Item { net: 1, ..f };
        let area = Area { x0: pick(), y0: pick(), x1: pick(), y1: pick() };
        assert_eq!(fine(&e, &f), spec::fine(&e, &f));
        assert_eq!(touch(&e, &g), spec::touch(&e, &g));
        assert_eq!(placed(&area, &e), spec::placed(&area, &e));
    }
}

#[test]
fn boards_match_the_specification() {
    let mut rng = Rng(3);
    let mut cleans = 0;
    for _ in 0..300_000 {
        let area = Area { x0: rng.length(20), y0: rng.length(20), x1: 60 + rng.length(200), y1: 60 + rng.length(200) };
        let (fixed, routed) = (rng.items(3, 200), rng.items(4, 200));
        for e in &routed {
            assert_eq!(placed(&area, e), spec::placed(&area, e));
            assert_eq!(fine_all(e, &fixed), fixed.iter().all(|f| spec::fine(e, f)));
        }
        let answer = clean(&area, &fixed, &routed);
        assert_eq!(answer, spec::clean(&area, &fixed, &routed));
        cleans += (answer && routed.len() > 1) as u32;
    }
    assert!(cleans > 1000, "only {cleans} clean boards of two or more pieces");
}

#[test]
fn marks_are_never_forged_and_an_honest_certificate_is_accepted() {
    let mut rng = Rng(4);
    let mut far = 0;
    for _ in 0..100_000 {
        let items = rng.items(12, 40);
        let n = items.len() as u64;
        let roots: Vec<u32> = (0..rng.below(4)).map(|_| rng.below(n + 2) as u32).collect();
        assert_eq!(lone(&items, &roots), spec::lone(&items, &roots));
        let truth = spec::reachable(&items, &roots);

        // Random links, most of them false: no mark without a real chain.
        let links: Vec<Link> = (0..rng.below(40)).map(|_| Link { from: rng.below(n + 2) as u32, to: rng.below(n + 2) as u32 }).collect();
        let marks = reach(&items, &roots, &links);
        assert_eq!(marks.len(), items.len());
        assert!((0..items.len()).all(|i| !marks[i] || truth[i]), "a mark without a chain");

        // Every pair, as often as a chain can be long: every reachable item is marked.
        let all: Vec<Link> = (0..n).flat_map(|_| (0..n).flat_map(move |a| (0..n).map(move |b| Link { from: a as u32, to: b as u32 }))).collect();
        assert_eq!(reach(&items, &roots, &all), truth);
        far += (truth.iter().filter(|t| **t).count() > roots.len()) as u32;
    }
    assert!(far > 1000, "only {far} cases with a chain");
}
